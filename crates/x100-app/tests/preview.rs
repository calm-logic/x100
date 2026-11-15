//! The Preview tab against a real daemon on the fake clock, with a shell script standing in for
//! the WebKitGTK helper, since GPUI's test window has no X11 window to put a page in:
//!
//! - Opening the tab on a project with an address starts the helper on the window, opens the
//!   address and places the page exactly over the panel's page area, in device pixels.
//! - What the helper says about the page is the address bar and Back; Back and Reload reach it.
//! - A click in the app after the page took focus hands focus back first.
//! - Another tab, or another project, hides the page; coming back places it again.
//! - Closing the window stops the helper.
//! - With no address, a static build in the project's folder is offered, and opening it shows it
//!   in the panel.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use gpui::{VisualTestContext, WindowHandle};
use x100_app::preview::{PageHelper, PreviewView};
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_preview::{Command, Page, Rect};
use x100_proto::CreateProject;

const ADDRESS: &str = "http://127.0.0.1:9/";
const WINDOW: u64 = 4242;

fn script() -> String {
    format!(
        r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ input_contains = "SERVE" }}
repeat = true
steps = [
  {{ call = {{ set_preview = {{ url = "{ADDRESS}" }} }} }},
  {{ text = "serving" }},
]

[[turn]]
repeat = true
steps = [{{ text = "noted" }}]
"##
    )
}

/// A helper that logs its arguments and each command to `heard.log`. A load is answered with the
/// page at `/about` that can go back, Back with the first page, and the first placing with the
/// builder clicking into the page.
fn fake_helper(dir: &Path) -> (PathBuf, PathBuf) {
    let log = dir.join("heard.log");
    let program = dir.join("helper.sh");
    std::fs::write(
        &program,
        format!(
            r#"#!/bin/sh
echo "args $*" >> '{log}'
placed=
while IFS= read -r line; do
  echo "$line" >> '{log}'
  case "$line" in
    *'"do":"load"'*) echo '{{"event":"page","url":"{ADDRESS}about","can_go_back":true,"loading":false}}' ;;
    *'"do":"back"'*) echo '{{"event":"page","url":"{ADDRESS}","can_go_back":false,"loading":false}}' ;;
    *'"do":"place"'*) [ -z "$placed" ] && placed=1 && echo '{{"event":"focused"}}' ;;
  esac
done
echo eof >> '{log}'
"#,
            log = log.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    (program, log)
}

/// What the helper has heard: its arguments, then each command.
fn heard(log: &Path) -> (String, Vec<Command>) {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let mut lines = text.lines();
    let args = lines.next().unwrap_or_default().to_owned();
    let commands = lines
        .take_while(|l| *l != "eof")
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l:?}: {e}")))
        .collect();
    (args, commands)
}

fn ended(log: &Path) -> bool {
    std::fs::read_to_string(log).is_ok_and(|t| t.lines().last() == Some("eof"))
}

struct Open {
    _run: Run,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
    log: PathBuf,
    folder: PathBuf,
}

impl Open {
    /// A project on a folder of its own (`prepare` fills it first) whose chief was sent `first`,
    /// the fake helper installed, and the window open on it.
    fn start(
        first: &str,
        prepare: impl FnOnce(&Path),
        done: impl Fn(&ProjectState) -> bool,
    ) -> Open {
        let mut run = Run::scripted(&script());
        let client = run.client();
        let folder = run.daemon.dir.path().join("site");
        std::fs::create_dir_all(&folder).unwrap();
        prepare(&folder);
        let project = run.rt.block_on(async {
            let project = client
                .request(CreateProject {
                    dir: Some(folder.to_string_lossy().into_owned()),
                    settings: None,
                })
                .await
                .expect("the project is created")
                .project;
            client
                .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
                .await
                .expect("the client holds it");
            client
                .send_chat(project, first, vec![], None)
                .await
                .expect("the first message is sent");
            project
        });
        run.settle(&client, project);
        assert!(
            done(&client.project(project).unwrap()),
            "the chief did what it was sent"
        );

        let (program, log) = fake_helper(run.daemon.dir.path());
        run.cx.update(|cx| {
            cx.set_global(PageHelper {
                program,
                window: Some(WINDOW),
            })
        });
        let (window, mut vcx) = run.open(client.clone());
        pump_until(&mut vcx, "the main panel opens", |vcx| {
            bounds(vcx, "tab-Preview").is_some()
        });
        Open {
            _run: run,
            project,
            window,
            vcx,
            log,
            folder,
        }
    }

    fn preview(&mut self) -> gpui::Entity<PreviewView> {
        let main = self
            .window
            .read_with(&self.vcx, |shell, _| {
                shell.project(self.project).unwrap().main.clone()
            })
            .unwrap();
        self.vcx
            .read(|cx| main.read(cx).tab_view::<PreviewView>(Tab::Preview))
            .expect("the Preview tab has been opened")
    }

    fn main(&mut self) -> gpui::Entity<MainPanel> {
        self.window
            .read_with(&self.vcx, |shell, _| {
                shell.project(self.project).unwrap().main.clone()
            })
            .unwrap()
    }

    /// The page area's place in device pixels, as the helper should be told it.
    fn page_rect(&mut self) -> Rect {
        let b = bounds(&mut self.vcx, "preview-page").expect("the page area is drawn");
        let scale = self.vcx.update(|window, _| window.scale_factor());
        let d = |p: gpui::Pixels| (f32::from(p) * scale).round();
        Rect {
            x: d(b.origin.x) as i32,
            y: d(b.origin.y) as i32,
            width: d(b.size.width) as u32,
            height: d(b.size.height) as u32,
        }
    }

    fn commands(&self) -> Vec<Command> {
        heard(&self.log).1
    }

    fn wait_for_commands(&mut self, what: &str, want: &[Command]) {
        let log = self.log.clone();
        pump_until(&mut self.vcx, what, |_| heard(&log).1 == want);
    }
}

#[test]
fn the_page_shows_in_the_panel_follows_it_and_stops_with_the_window() {
    let mut o = Open::start(
        "SERVE the site",
        |_| {},
        |p| p.project().unwrap().preview.as_deref() == Some(ADDRESS),
    );
    assert!(
        !o.log.exists(),
        "nothing starts the helper before the tab opens"
    );

    click(&mut o.vcx, "tab-Preview");
    let preview = o.preview();
    pump_until(&mut o.vcx, "the helper says where the page is", |vcx| {
        vcx.read(|cx| preview.read(cx).page().cloned()).is_some()
    });
    let rect = o.page_rect();
    let (args, _) = heard(&o.log);
    assert_eq!(args, format!("args --parent {WINDOW}"));
    let mut want = vec![
        Command::Load {
            url: ADDRESS.into(),
        },
        Command::Place(rect),
    ];
    o.wait_for_commands("the page is opened and placed over the page area", &want);
    assert_eq!(
        o.vcx.read(|cx| preview.read(cx).page().cloned()),
        Some(Page {
            url: format!("{ADDRESS}about"),
            can_go_back: true,
            loading: false,
        }),
        "the address bar shows where the page is now"
    );

    // The fake took focus when first placed, so the first click in the app hands it back.
    pump_until(&mut o.vcx, "the page has focus", |vcx| {
        vcx.read(|cx| preview.read(cx).has_focus())
    });
    click(&mut o.vcx, "preview-back");
    want.extend([Command::Blur, Command::Back]);
    o.wait_for_commands("focus comes back, then Back", &want);
    pump_until(&mut o.vcx, "Back is off on the first page", |vcx| {
        vcx.read(|cx| preview.read(cx).page().is_some_and(|p| !p.can_go_back))
    });
    click(&mut o.vcx, "preview-reload");
    want.push(Command::Reload);
    o.wait_for_commands("Reload, with no second Blur", &want);
    click(&mut o.vcx, "preview-back");
    pump(&mut o.vcx);
    assert_eq!(o.commands(), want, "Back does nothing on the first page");

    click(&mut o.vcx, "tab-Team");
    want.push(Command::Hide);
    o.wait_for_commands("another tab hides the page", &want);
    click(&mut o.vcx, "tab-Preview");
    want.push(Command::Place(o.page_rect()));
    o.wait_for_commands("coming back places it again", &want);

    // Another project's panel: the start of a new one.
    let session = o
        .window
        .read_with(&o.vcx, |shell, _| shell.session().clone())
        .unwrap();
    o.vcx
        .update(|_, cx| session.update(cx, |s, cx| s.start_new(cx)));
    want.push(Command::Hide);
    o.wait_for_commands("the panel going hides the page", &want);
    assert!(o.vcx.read(|cx| preview.read(cx).showing()));
    let main = o.main();
    assert_eq!(o.vcx.read(|cx| main.read(cx).open_tab()), Tab::Preview);

    // The test's own handles would keep the view, and so the helper, alive.
    drop((preview, main, session));
    o.vcx.update(|window, _| window.remove_window());
    let log = o.log.clone();
    pump_until(&mut o.vcx, "closing the window stops the helper", |_| {
        ended(&log)
    });
}

#[test]
fn a_static_build_is_offered_and_opens_in_the_panel() {
    let mut o = Open::start(
        "Hello",
        |dir| std::fs::write(dir.join("index.html"), "<h1>hi</h1>").unwrap(),
        |p| p.project().unwrap().preview.is_none(),
    );
    click(&mut o.vcx, "tab-Preview");
    let preview = o.preview();
    let page = o.folder.join("index.html");
    assert_eq!(
        o.vcx
            .read(|cx| preview.read(cx).static_build().map(Path::to_path_buf)),
        Some(page.clone())
    );
    assert!(!o.log.exists(), "nothing shows until the builder asks");

    click(&mut o.vcx, "preview-open-static");
    let url = url::Url::from_file_path(&page).unwrap().to_string();
    pump_until(
        &mut o.vcx,
        "the static build is opened in the panel",
        |_| heard(&o.log).1.first() == Some(&Command::Load { url: url.clone() }),
    );
}
