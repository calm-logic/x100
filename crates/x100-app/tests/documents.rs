mod common;

use common::open::{Open, settled};
use common::*;
use gpui::{Modifiers, point, px};
use x100_app::found::{At, FileTarget};
use x100_app::tabs::saved::TabsFolder;
use x100_app::tabs::{self, Item, Tab};
use x100_app::viewer::{Body, FileView};
use x100_core::id::AgentId;
use x100_proto::{CreateProject, FileFrom, FoundPath, PauseProject, ProjectSource};

const UNICODE: &str = "# Café\n\néab_cd, naïve_name and “quoted”_words.\n\n`élan_vital` 日本_語\n";

fn at(o: &Open, path: &str, from: FileFrom) -> tabs::Open {
    tabs::Open::File(FileTarget::Repo {
        project: o.project,
        found: FoundPath {
            path: path.into(),
            from,
        },
        at: None,
    })
}

fn commit(o: &Open, files: &[(&str, &str)]) {
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    commit_files(&dir, files, "Documents");
}

fn say(o: &Open, what: &str) {
    o.run
        .rt
        .block_on(o.client.send_chat(o.project, what, vec![], None))
        .expect("the message is sent");
}

fn read(o: &mut Open) -> Option<(String, Vec<u8>)> {
    pump(&mut o.vcx);
    let main = o.main();
    o.vcx.read(|cx| {
        let file = main.read(cx).shown_view::<FileView>()?;
        let loaded = file.read(cx).loaded()?;
        Some((loaded.path.clone(), loaded.data.clone()))
    })
}

fn shows(o: &mut Open, path: &str) {
    for _ in 0..400 {
        if read(o).is_some_and(|(p, _)| p == path) {
            return pump(&mut o.vcx);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("{path} is not shown: {:?}", o.item());
}

fn open(o: &mut Open, path: &str) {
    let target = at(o, path, FileFrom::Main);
    o.follow(target);
    shows(o, path);
}

fn click_first_words(o: &mut Open, what: &str, done: impl Fn(&mut Open) -> bool) {
    for _ in 0..200 {
        pump(&mut o.vcx);
        if let Some(page) = bounds(&mut o.vcx, "file-markdown") {
            o.vcx.simulate_click(
                point(page.left() + px(22.), page.top() + px(25.)),
                Modifiers::none(),
            );
            pump(&mut o.vcx);
        }
        if done(o) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{what}: {:?} is shown", o.item());
}

fn is_shown(o: &Open, path: &str) -> bool {
    matches!(o.item(), Some(Item::File(FileTarget::Repo { found, .. })) if found.path == path)
}

fn is_at_heading(o: &mut Open) -> bool {
    let (Some(page), Some(heading)) = (
        bounds(&mut o.vcx, "file-markdown"),
        bounds(&mut o.vcx, "file-heading"),
    ) else {
        return false;
    };
    heading.top() >= page.top() - px(1.) && heading.top() < page.bottom()
}

fn filler() -> String {
    "A line that fills the page.\n\n".repeat(80)
}

#[test]
fn words_outside_ascii_beside_an_underscore_are_drawn_and_come_back_after_a_restart() {
    let mut o = settled();
    let kept = tempfile::tempdir().unwrap();
    o.vcx
        .update(|_, cx| cx.set_global(TabsFolder::at(kept.path().to_owned())));
    commit(
        &o,
        &[("docs/café_menu.md", UNICODE), ("specs/menu.md", UNICODE)],
    );
    for path in ["docs/café_menu.md", "specs/menu.md"] {
        open(&mut o, path);
        assert!(bounds(&mut o.vcx, "file-markdown").is_some());
    }
    o.vcx.update(|window, _| window.remove_window());
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the document is drawn again", |vcx| {
        bounds(vcx, "file-markdown").is_some()
    });
    assert!(is_shown(&o, "specs/menu.md"));
}

#[test]
fn a_link_in_a_document_opens_the_file_beside_it_or_its_own_heading() {
    let mut o = settled();
    let here = format!(
        "[Later](#later)\n\n{}## Later\n\nHere.\n\n{}",
        filler(),
        filler()
    );
    commit(
        &o,
        &[
            ("README.md", "# The root\n"),
            ("docs/README.md", "# The docs\n"),
            ("docs/guide.md", "[Read it](README.md) first.\n"),
            ("docs/up.md", "[Read it](../README.md) first.\n"),
            ("docs/out.md", "[Read it](../../README.md) first.\n"),
            ("docs/here.md", &here),
            ("docs/cross.md", "[There](here.md#later) it is.\n"),
        ],
    );
    open(&mut o, "docs/guide.md");
    click_first_words(&mut o, "the file beside it", |o| {
        is_shown(o, "docs/README.md")
    });
    open(&mut o, "docs/up.md");
    click_first_words(&mut o, "the folder above", |o| is_shown(o, "README.md"));

    open(&mut o, "docs/out.md");
    for _ in 0..20 {
        let page = bounds(&mut o.vcx, "file-markdown").unwrap();
        o.vcx.simulate_click(
            point(page.left() + px(22.), page.top() + px(25.)),
            Modifiers::none(),
        );
        pump(&mut o.vcx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(is_shown(&o, "docs/out.md"), "nothing outside the project");

    open(&mut o, "docs/here.md");
    assert!(!is_at_heading(&mut o));
    let tabs = o.items().len();
    click_first_words(&mut o, "its own heading", is_at_heading);
    assert_eq!(o.items().len(), tabs, "in the same tab");

    open(&mut o, "docs/cross.md");
    click_first_words(&mut o, "a heading elsewhere", |o| {
        is_shown(o, "docs/here.md") && is_at_heading(o)
    });
    o.follow(tabs::Open::Tab(Tab::Agents));
    open(&mut o, "docs/cross.md");
    click_first_words(&mut o, "the open tab again", |o| {
        is_shown(o, "docs/here.md") && is_at_heading(o)
    });
    assert_eq!(o.items().len(), tabs + 1);
}

#[test]
fn a_spec_open_in_a_tab_shows_a_newer_commit_and_its_new_headings() {
    let mut o = settled();
    let spec = |heading: &str| format!("# Site\n\n{}## {heading}\n\n{}", filler(), filler());
    commit(&o, &[("specs/site.md", &spec("Waitlist"))]);
    say(&o, "It is in specs/site.md.");
    let follow = |o: &mut Open, heading: &str| {
        o.follow(tabs::Open::Spec {
            path: "specs/site.md".into(),
            heading: Some(heading.into()),
        });
    };
    follow(&mut o, "waitlist");
    shows(&mut o, "specs/site.md");
    assert!(is_at_heading(&mut o));

    let newer = spec("Pricing");
    commit(&o, &[("specs/site.md", &newer)]);
    say(&o, "I changed it.");
    follow(&mut o, "pricing");
    for _ in 0..400 {
        if read(&mut o).is_some_and(|(_, text)| text == newer.as_bytes()) && is_at_heading(&mut o) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the newer spec is not shown at its new heading");
}

#[test]
fn a_spec_tab_goes_when_the_last_spec_leaves_main() {
    let mut o = settled();
    click(&mut o.vcx, "tab-Specs");
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    std::fs::remove_dir_all(dir.join("specs")).unwrap();
    commit_files(&dir, &[("other.txt", "x\n")], "No specs any more");
    say(&o, "I removed the specs.");
    pump_until(&mut o.vcx, "the Specs tab goes", |vcx| {
        bounds(vcx, "tab-Specs").is_none()
    });
    assert_eq!(o.tab(), Some(Tab::Agents));
}

#[test]
fn every_page_read_is_read_again_when_the_file_changes_by_as_many_bytes() {
    let mut o = settled();
    let long = |last: &str| format!("{}{last}\n", "the same line\n".repeat(200_000));
    let (old, new) = (long("old"), long("new"));
    commit(&o, &[("long.txt", &old)]);
    open(&mut o, "long.txt");
    let file = o.view::<FileView>();
    file.update(&mut o.vcx, |f, cx| f.load_more(cx));
    let whole = |o: &mut Open, want: &str| {
        for _ in 0..400 {
            if read(o).is_some_and(|(_, text)| text == want.as_bytes()) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        false
    };
    assert!(whole(&mut o, &old), "both pages are read");
    commit(&o, &[("long.txt", &new)]);
    say(&o, "It landed.");
    assert!(whole(&mut o, &new), "the second page is the new one");
    let line = o.vcx.read(|cx| match file.read(cx).body() {
        Some(Body::Text(t)) => t.read(cx).line(200_000).map(str::to_owned),
        _ => None,
    });
    assert_eq!(line.as_deref(), Some("new"));
}

fn another_project(o: &Open) -> x100_core::id::ProjectId {
    o.run.rt.block_on(async {
        let project = o
            .client
            .request(CreateProject {
                source: ProjectSource::New {
                    name: "Orchard".into(),
                },
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        o.client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        project
    })
}

fn shot() -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::from_pixel(64, 48, image::Rgba([90, 160, 90, 255]))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

#[test]
fn a_picture_found_late_waits_for_its_own_tab_and_a_free_lightbox() {
    let mut o = settled();
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    std::fs::write(dir.join("shot.data"), shot()).unwrap();
    std::fs::write(dir.join("first.png"), shot()).unwrap();
    commit(&o, &[("notes.txt", "x\n")]);
    let orchard = another_project(&o);
    let session = o
        .vcx
        .read(|cx| o.window.read(cx).unwrap().session().clone());
    let lightbox = |o: &Open| {
        o.vcx
            .read(|cx| session.read(cx).lightbox().map(|l| l.entity_id()))
    };

    let late = at(&o, "shot.data", FileFrom::Main);
    o.follow(late.clone());
    session.update(&mut o.vcx, |s, cx| s.select(orchard, cx));
    for _ in 0..40 {
        pump(&mut o.vcx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(lightbox(&o), None, "another project is not covered");

    let png = at(&o, "first.png", FileFrom::Main);
    let project = o.project;
    session.update(&mut o.vcx, |s, cx| s.select(project, cx));
    pump_until(&mut o.vcx, "back in the project, it opens", |vcx| {
        vcx.read(|cx| session.read(cx).lightbox().is_some())
    });
    assert_eq!(o.items(), [], "its tab has gone");
    let close = |o: &mut Open| {
        session.update(&mut o.vcx, |s, cx| s.set_lightbox(None, cx));
        pump(&mut o.vcx);
    };
    close(&mut o);

    o.follow(late);
    o.follow(png);
    let first = lightbox(&o);
    assert!(first.is_some());
    for _ in 0..40 {
        pump(&mut o.vcx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(lightbox(&o), first, "the open picture stays");
    close(&mut o);
    pump_until(&mut o.vcx, "then the late one opens", |vcx| {
        vcx.read(|cx| session.read(cx).lightbox().is_some())
    });
}

#[test]
fn a_worktrees_file_that_lands_shows_mains_text_under_mains_name() {
    let mut o = settled();
    let lead: AgentId = o.state().project().unwrap().lead;
    let project = o.project;
    o.run
        .rt
        .block_on(o.client.request(PauseProject { project }))
        .expect("no turn brings main into the worktree");
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    let worktree = x100_store::Git::new(dir).worktree_path(lead);
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join("plan.txt"), "draft\n").unwrap();
    let mine = at(&o, "plan.txt", FileFrom::Worktree { agent: lead });
    o.follow(mine);
    shows(&mut o, "plan.txt");
    let file = o.view::<FileView>();
    let origin = |o: &Open| {
        o.vcx
            .read(|cx| file.read(cx).loaded().unwrap().origin.clone())
    };
    assert!(origin(&o).contains("worktree"), "{}", origin(&o));

    std::fs::remove_dir_all(&worktree).unwrap();
    commit(&o, &[("plan.txt", "final\n")]);
    say(&o, "It landed.");
    pump_until(&mut o.vcx, "main's text is shown", |vcx| {
        vcx.read(|cx| file.read(cx).loaded().is_some_and(|l| l.data == b"final\n"))
    });
    assert!(origin(&o).starts_with("main at "), "{}", origin(&o));
}

#[test]
fn a_heading_is_kept_in_the_link_and_not_in_the_tab() {
    let mut o = settled();
    commit(&o, &[("docs/a.md", "# A\n\n## B\n")]);
    let target = FileTarget::main(o.project, "docs/a.md".into(), Some("b".into()));
    assert_eq!(target.at(), Some(&At::Heading("b".into())));
    o.follow(tabs::Open::File(target));
    shows(&mut o, "docs/a.md");
    assert!(matches!(
        o.item(),
        Some(Item::File(FileTarget::Repo { at: None, .. }))
    ));
}
