mod common;

use std::path::{Path, PathBuf};

use common::helper::{FakeHelper, WINDOW};
use common::*;
use gpui::{VisualTestContext, WindowHandle};
use x100_app::preview::PreviewView;
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_app::web::PageView;
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_preview::{Command, Page, Rect};
use x100_proto::CreateProject;

const ADDRESS: &str = "http://127.0.0.1:9/start/";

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

struct Open {
    _run: Run,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
    helper: FakeHelper,
    folder: PathBuf,
}

impl Open {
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
                    source: x100_proto::ProjectSource::Local {
                        path: folder.to_string_lossy().into_owned(),
                        name: None,
                    },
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
            "the project lead did what it was sent"
        );

        let helper = FakeHelper::new(run.daemon.dir.path());
        run.cx.update(|cx| cx.set_global(helper.global()));
        let (window, mut vcx) = run.open(client.clone());
        pump_until(&mut vcx, "the main panel opens", |vcx| {
            bounds(vcx, "tab-Preview").is_some()
        });
        Open {
            _run: run,
            project,
            window,
            vcx,
            helper,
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

    fn page(&mut self) -> gpui::Entity<PageView> {
        let preview = self.preview();
        self.vcx
            .read(|cx| preview.read(cx).page().cloned())
            .expect("the preview has a page")
    }

    fn main(&mut self) -> gpui::Entity<MainPanel> {
        self.window
            .read_with(&self.vcx, |shell, _| {
                shell.project(self.project).unwrap().main.clone()
            })
            .unwrap()
    }

    fn page_rect(&mut self) -> Rect {
        let b = bounds(&mut self.vcx, "page").expect("the page area is drawn");
        let scale = self.vcx.update(|window, _| window.scale_factor());
        let d = |p: gpui::Pixels| (f32::from(p) * scale).round();
        Rect {
            x: d(b.origin.x) as i32,
            y: d(b.origin.y) as i32,
            width: d(b.size.width) as u32,
            height: d(b.size.height) as u32,
        }
    }

    fn wait_for_commands(&mut self, what: &str, want: &[Command]) {
        self.helper.wait_for(&mut self.vcx, 0, what, want);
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
        o.helper.started() == 0,
        "nothing starts the helper before the tab opens"
    );

    click(&mut o.vcx, "tab-Preview");
    let page = o.page();
    pump_until(&mut o.vcx, "the helper says where the page is", |vcx| {
        vcx.read(|cx| page.read(cx).page().is_some())
    });
    let rect = o.page_rect();
    assert_eq!(
        o.helper.args(0),
        format!("args --parent {WINDOW} --pages web")
    );
    let mut want = vec![
        Command::Load {
            url: ADDRESS.into(),
        },
        Command::Place(rect),
    ];
    o.wait_for_commands("the page is opened and placed over the page area", &want);
    assert_eq!(
        o.vcx.read(|cx| page.read(cx).page().cloned()),
        Some(Page {
            url: format!("{ADDRESS}about"),
            title: "About".into(),
            can_go_back: true,
            loading: false,
        }),
        "the address bar shows where the page is now"
    );

    pump_until(&mut o.vcx, "the page has focus", |vcx| {
        vcx.read(|cx| page.read(cx).has_focus())
    });
    click(&mut o.vcx, "page-back");
    want.extend([Command::Blur, Command::Back]);
    o.wait_for_commands("focus comes back, then Back", &want);
    pump_until(&mut o.vcx, "Back is off on the first page", |vcx| {
        vcx.read(|cx| page.read(cx).page().is_some_and(|p| !p.can_go_back))
    });
    click(&mut o.vcx, "page-reload");
    want.push(Command::Reload);
    o.wait_for_commands("Reload, with no second Blur", &want);
    click(&mut o.vcx, "page-back");
    pump(&mut o.vcx);
    assert_eq!(
        o.helper.commands(0),
        want,
        "Back does nothing on the first page"
    );

    click(&mut o.vcx, "tab-Tasks");
    want.push(Command::Hide);
    o.wait_for_commands("another tab hides the page", &want);
    click(&mut o.vcx, "tab-Preview");
    want.push(Command::Place(o.page_rect()));
    o.wait_for_commands("coming back places it again", &want);

    let session = o
        .window
        .read_with(&o.vcx, |shell, _| shell.session().clone())
        .unwrap();
    o.vcx
        .update(|_, cx| session.update(cx, |s, cx| s.start_new(cx)));
    want.push(Command::Hide);
    o.wait_for_commands("the panel going hides the page", &want);
    assert!(o.vcx.read(|cx| page.read(cx).is_live()));
    let main = o.main();
    assert_eq!(
        o.vcx.read(|cx| main.read(cx).open_tab()),
        Some(Tab::Preview)
    );

    drop((page, main, session));
    o.vcx.update(|window, _| window.remove_window());
    let helper = &o.helper;
    pump_until(&mut o.vcx, "closing the window stops the helper", |_| {
        helper.has_ended(0)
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
    assert!(
        o.helper.started() == 0,
        "nothing shows until the builder asks"
    );

    click(&mut o.vcx, "preview-open-static");
    let url = url::Url::from_file_path(&page).unwrap().to_string();
    pump_until(
        &mut o.vcx,
        "the static build is opened in the panel",
        |_| o.helper.commands(0).first() == Some(&Command::Load { url: url.clone() }),
    );
}
