mod common;

use common::open::{Open, settled};
use common::*;
use gpui::{Modifiers, point, px};
use x100_app::found::{At, FileTarget};
use x100_app::specs::SpecsView;
use x100_app::tabs::saved::TabsFolder;
use x100_app::tabs::{self, Item, Tab};
use x100_app::viewer::{Body, FileView};
use x100_core::id::AgentId;
use x100_core::repo_file::TEXT_PAGE;
use x100_proto::{CreateProject, FileFrom, FindPaths, FoundPath, PauseProject, ProjectSource};

const UNICODE: &str = "# Café\n\néab_cd, naïve_name and “quoted”_words.\n\n`élan_vital` 日本_語\n";

fn at(o: &Open, path: &str, from: FileFrom) -> tabs::Open {
    tabs::Open::File(FileTarget::Repo {
        project: o.project,
        found: FoundPath {
            path: path.into(),
            from,
        },
        at: None,
        picked: false,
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

fn spec_heading(o: &mut Open, path: &str, anchor: &str) -> &'static str {
    pump_until(&mut o.vcx, "Specs is available", |vcx| {
        bounds(vcx, "tab-Specs").is_some()
    });
    click(&mut o.vcx, "tab-Specs");
    let specs = o.view::<SpecsView>();
    let mut selector = None;
    pump_until(&mut o.vcx, "the heading is listed", |vcx| {
        selector = vcx.read(|cx| {
            let list = specs.read(cx).list()?.as_ref().ok()?;
            let (file, listed) = list
                .files
                .iter()
                .enumerate()
                .find(|(_, f)| f.path == path)?;
            let heading = listed.headings.iter().position(|h| h.anchor == anchor)?;
            Some(leak(format!("spec-heading-{file}-{heading}")))
        });
        selector.is_some()
    });
    selector.unwrap()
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
    o.follow(tabs::Open::Tab(Tab::Tasks));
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
    let old = spec("Waitlist");
    let path = "specs/site.md";
    commit(&o, &[(path, &old), ("specs/z-old.md", "# Old\n")]);
    say(&o, "It is in specs/site.md.");
    let heading = spec_heading(&mut o, path, "waitlist");
    let specs = o.view::<SpecsView>();
    click(&mut o.vcx, heading);
    shows(&mut o, path);
    assert!(is_at_heading(&mut o));

    let newer = spec("Checkout");
    assert_eq!(old.len(), newer.len());
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    std::fs::rename(dir.join("specs/z-old.md"), dir.join("specs/z-new.md")).unwrap();
    commit(&o, &[(path, &newer)]);
    say(&o, "I changed it.");
    let heading = spec_heading(&mut o, path, "checkout");
    o.vcx.read(|cx| {
        let list = specs.read(cx).list().unwrap().as_ref().unwrap();
        assert!(!list.files.iter().any(|f| f.path == "specs/z-old.md"));
        assert!(list.files.iter().any(|f| f.path == "specs/z-new.md"));
        let site = list.files.iter().find(|f| f.path == path).unwrap();
        assert!(!site.headings.iter().any(|h| h.anchor == "waitlist"));
    });
    click(&mut o.vcx, "tab-Specs-close");
    click(&mut o.vcx, "tab-icon-Specs");
    click(&mut o.vcx, heading);
    for _ in 0..400 {
        if read(&mut o).is_some_and(|(_, text)| text == newer.as_bytes()) && is_at_heading(&mut o) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the newer spec is not shown at its new heading");
}

#[test]
fn clicking_a_listed_heading_reads_and_scrolls_to_its_later_page() {
    let mut o = settled();
    let path = "specs/long.md";
    let padding = "This line is inside a Markdown comment.\n";
    let before = format!(
        "# Introduction\n\n{}<!--\n{}-->\n\n",
        filler(),
        padding.repeat(TEXT_PAGE as usize / padding.len() + 1)
    );
    assert!(before.len() > TEXT_PAGE as usize);
    let long = format!("{before}## Later heading\n\n{}", filler());
    commit(&o, &[(path, &long)]);
    say(&o, "The long spec is ready.");

    let heading = spec_heading(&mut o, path, "later-heading");
    click(&mut o.vcx, heading);
    shows(&mut o, path);
    assert!(
        is_at_heading(&mut o),
        "the later heading is in the viewport"
    );
    assert!(read(&mut o).is_some_and(|(_, bytes)| bytes == long.as_bytes()));

    let page = bounds(&mut o.vcx, "file-markdown").unwrap();
    o.vcx.simulate_event(gpui::ScrollEvent {
        position: page.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(4000.))),
        ..Default::default()
    });
    pump(&mut o.vcx);
    assert!(!is_at_heading(&mut o), "the document is scrolled away");
    let heading = spec_heading(&mut o, path, "later-heading");
    click(&mut o.vcx, heading);
    shows(&mut o, path);
    assert!(
        is_at_heading(&mut o),
        "clicking again returns to the heading"
    );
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
    assert_eq!(o.tab(), Some(Tab::Tasks));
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

#[test]
fn a_table_refreshes_loaded_rows_of_the_same_size_under_the_new_commit() {
    let mut o = settled();
    let path = "report.csv";
    let value = "x".repeat(8 * 1024);
    let row = format!("sample,{value}\n");
    let before = format!("name,result\n{}", row.repeat(270));
    assert!(before.len() > TEXT_PAGE as usize);
    commit(&o, &[(path, &format!("{before}last,old\n"))]);
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    let size = std::fs::metadata(dir.join(path)).unwrap().len();
    let repo = x100_store::Git::new(dir.clone());
    let old_commit = repo.resolve("HEAD").unwrap();
    open(&mut o, path);
    let file = o.view::<FileView>();
    let cell = |vcx: &gpui::VisualTestContext, n: usize| {
        vcx.read(|cx| match file.read(cx).body() {
            Some(Body::Table(view)) => view.read(cx).table().rows.get(n)?.get(1).cloned(),
            _ => None,
        })
    };
    assert_eq!(cell(&o.vcx, 270), None, "the last row is on page two");
    click(&mut o.vcx, "file-more");
    pump_until(&mut o.vcx, "page two is drawn", |vcx| {
        cell(vcx, 270).as_deref() == Some("old")
    });

    let newer = format!("{before}last,new\n");
    assert_eq!(size, newer.len() as u64);
    commit_files(&dir, &[(path, &newer)], "Update a row on page two");
    let new_commit = repo.resolve("HEAD").unwrap();
    assert_ne!(old_commit, new_commit);
    say(&o, "The table changed.");
    pump_until(
        &mut o.vcx,
        "the new commit appears in the file header",
        |vcx| {
            vcx.read(|cx| {
                file.read(cx)
                    .loaded()
                    .is_some_and(|l| l.origin.ends_with(&new_commit.0[..8]))
            })
        },
    );
    assert_eq!(cell(&o.vcx, 270).as_deref(), Some("new"));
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
fn a_saved_main_tab_is_dropped_if_only_the_leads_worktree_has_the_file() {
    let mut o = settled();
    let project = o.project;
    let lead = o.state().project().unwrap().lead;
    let kept = tempfile::tempdir().unwrap();
    o.vcx
        .update(|_, cx| cx.set_global(TabsFolder::at(kept.path().to_owned())));
    o.run
        .rt
        .block_on(o.client.request(PauseProject { project }))
        .unwrap();
    let dir = o.run.rt.block_on(code_dir(&o.client, project));
    let path = "plan.txt";
    commit_files(&dir, &[(path, "main version\n")], "Plan on main");
    open(&mut o, path);
    assert!(kept.path().join(format!("{project}.json")).is_file());
    o.vcx.update(|window, _| window.remove_window());

    std::fs::remove_file(dir.join(path)).unwrap();
    commit_files(&dir, &[], "Plan leaves main");
    let repo = x100_store::Git::new(dir.clone());
    let worktree = o
        .state()
        .latest_run(lead)
        .map(|run| repo.run_worktree_path(lead, run.run.id))
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| repo.worktree_path(lead));
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join(path), "worktree version\n").unwrap();
    let found = o
        .run
        .rt
        .block_on(o.client.request(FindPaths {
            readable: false,
            project,
            from: FileFrom::Main,
            paths: vec![path.into()],
        }))
        .unwrap();
    assert_eq!(
        found.found,
        [Some(FoundPath {
            path: path.into(),
            from: FileFrom::Worktree { agent: lead },
        })]
    );

    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    let main = o.main();
    pump_until(&mut o.vcx, "the saved main tab is dropped", |vcx| {
        vcx.read(|cx| main.read(cx).strip().items().next().is_none())
    });
    assert!(o.items().is_empty());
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
