mod common;

use std::path::{Path, PathBuf};

use common::open::{Open, settled};
use common::*;
use gpui::Entity;
use x100_app::found::FileTarget;
use x100_app::git::{GitPlace, GitView};
use x100_app::tabs::saved::TabsFolder;
use x100_app::tabs::{self, Item};
use x100_app::viewer::FileView;
use x100_app::viewer::folders::FolderPicker;
use x100_core::git::CommitId;

const STUDIES: &str = "brand/studies.md";

fn branded() -> (Open, PathBuf) {
    let o = settled();
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    commit_files(
        &dir,
        &[
            (STUDIES, "# Studies\n\nOne.\n"),
            ("brand/notes.txt", "notes\n"),
            ("brand/marks/logo.txt", "logo\n"),
            ("brand/.env", "KEY=never\n"),
        ],
        "The brand",
    );
    (o, dir)
}

fn head(dir: &Path) -> CommitId {
    x100_store::Git::new(dir).resolve("HEAD").unwrap()
}

fn short(commit: &CommitId) -> &str {
    &commit.0[..8]
}

fn show_file(o: &mut Open, path: &str) -> Entity<FileView> {
    o.follow(tabs::Open::File(FileTarget::main(
        o.project,
        path.into(),
        None,
    )));
    pump(&mut o.vcx);
    let file: Entity<FileView> = o.view();
    let drawn = file.clone();
    pump_until(&mut o.vcx, "the file is read", move |vcx| {
        vcx.read(|cx| drawn.read(cx).loaded().is_some())
    });
    pump(&mut o.vcx);
    file
}

fn picker(o: &Open, file: &Entity<FileView>) -> Option<Entity<FolderPicker>> {
    o.vcx.read(|cx| file.read(cx).folder_picker().cloned())
}

fn listed(o: &mut Open, file: &Entity<FileView>, folder: &str) -> Vec<String> {
    let picker = picker(o, file).expect("the picker is open");
    let read = picker.clone();
    let folder = folder.to_owned();
    pump_until(&mut o.vcx, "the folder is listed", move |vcx| {
        vcx.read(|cx| {
            let picker = read.read(cx);
            picker.path() == folder && picker.names().iter().any(|name| *name != "..")
        })
    });
    pump(&mut o.vcx);
    o.vcx.read(|cx| {
        let names = picker.read(cx).names();
        names.into_iter().map(str::to_owned).collect()
    })
}

fn chosen(o: &Open, file: &Entity<FileView>) -> Option<String> {
    let picker = picker(o, file)?;
    o.vcx.read(|cx| picker.read(cx).chosen().map(str::to_owned))
}

fn shown_path(o: &Open) -> Option<String> {
    match o.item() {
        Some(Item::File(FileTarget::Repo { found, .. })) => Some(found.path),
        _ => None,
    }
}

fn commit_drawn(o: &mut Open, commit: &CommitId) -> Entity<GitView> {
    let view: Entity<GitView> = o.view();
    let (read, commit) = (view.clone(), commit.clone());
    pump_until(&mut o.vcx, "the commit is read", move |vcx| {
        vcx.read(|cx| {
            let diff = read.read(cx).diff();
            diff.is_some_and(|d| d.commit.commit == commit)
        })
    });
    pump(&mut o.vcx);
    view
}

#[test]
fn a_breadcrumb_lists_its_folder_and_a_picked_file_gets_its_own_tab() {
    let (mut o, _) = branded();
    let file = show_file(&mut o, STUDIES);
    click(&mut o.vcx, "file-crumb:/brand");
    assert_eq!(
        listed(&mut o, &file, "brand"),
        ["..", "marks", "notes.txt", "studies.md"]
    );
    assert_eq!(chosen(&o, &file).as_deref(), Some("studies.md"));
    let notes = o.vcx.read(|cx| {
        let picker = file.read(cx).folder_picker().unwrap();
        picker.read(cx).notes().to_vec()
    });
    assert_eq!(notes, ["1 credential file or folder is not shown."]);

    click(&mut o.vcx, "folder-row-marks");
    assert_eq!(listed(&mut o, &file, "brand/marks"), ["..", "logo.txt"]);
    click(&mut o.vcx, "folder-up");
    listed(&mut o, &file, "brand");
    assert_eq!(chosen(&o, &file).as_deref(), Some("marks"));
    click(&mut o.vcx, "folder-row-marks");
    listed(&mut o, &file, "brand/marks");
    click(&mut o.vcx, "folder-row-logo.txt");
    assert_eq!(shown_path(&o).as_deref(), Some("brand/marks/logo.txt"));
    assert_eq!(o.items().len(), 2, "the first file keeps its tab");
    assert!(picker(&o, &file).is_none());
    assert!(bounds(&mut o.vcx, "folder-picker").is_none());

    let file = show_file(&mut o, "brand/marks/logo.txt");
    click(&mut o.vcx, "file-crumb:/");
    assert!(listed(&mut o, &file, "").contains(&"brand".to_owned()));
    assert_eq!(chosen(&o, &file).as_deref(), Some("brand"));
    click(&mut o.vcx, "file-crumb:/");
    assert!(
        picker(&o, &file).is_none(),
        "a second click on the crumb closes its list"
    );
}

#[test]
fn the_folder_list_is_worked_with_the_keyboard_alone() {
    let (mut o, _) = branded();
    let file = show_file(&mut o, STUDIES);
    click(&mut o.vcx, "file-crumb:/brand");
    listed(&mut o, &file, "brand");
    press(&mut o.vcx, "home");
    assert_eq!(chosen(&o, &file).as_deref(), Some(".."));
    press(&mut o.vcx, "down");
    assert_eq!(chosen(&o, &file).as_deref(), Some("marks"));
    press(&mut o.vcx, "right");
    listed(&mut o, &file, "brand/marks");
    press(&mut o.vcx, "left");
    listed(&mut o, &file, "brand");
    assert_eq!(chosen(&o, &file).as_deref(), Some("marks"));
    press(&mut o.vcx, "down");
    press(&mut o.vcx, "enter");
    assert_eq!(shown_path(&o).as_deref(), Some("brand/notes.txt"));

    let file = show_file(&mut o, STUDIES);
    click(&mut o.vcx, "file-crumb:/brand");
    listed(&mut o, &file, "brand");
    press(&mut o.vcx, "escape");
    assert!(picker(&o, &file).is_none());
    assert_eq!(shown_path(&o).as_deref(), Some(STUDIES));
}

#[test]
fn main_opens_its_history_and_the_hash_opens_that_commit_with_its_diff() {
    let (mut o, dir) = branded();
    let before = head(&dir);
    commit_files(&dir, &[(STUDIES, "# Studies\n\nTwo.\n")], "Count again");
    let now = head(&dir);
    show_file(&mut o, STUDIES);
    click(&mut o.vcx, "file-origin-commit");
    assert_eq!(o.item(), Some(Item::Git(GitPlace::Commit(now.clone()))));
    commit_drawn(&mut o, &now);
    for drawn in [
        "git-summary",
        "git-changed-brand/studies.md",
        "git-file-brand/studies.md",
        "git-removed-brand/studies.md-3",
        "git-line-brand/studies.md-3",
    ] {
        assert!(bounds(&mut o.vcx, drawn).is_some(), "{drawn} is drawn");
    }

    show_file(&mut o, STUDIES);
    click(&mut o.vcx, "file-origin-main");
    assert_eq!(o.item(), Some(Item::Git(GitPlace::History)));
    assert_eq!(o.items().len(), 2, "the file and one Git tab");
    let view: Entity<GitView> = o.view();
    let read = view.clone();
    pump_until(&mut o.vcx, "the history is read", move |vcx| {
        vcx.read(|cx| !read.read(cx).commits().is_empty())
    });
    pump(&mut o.vcx);
    let subjects: Vec<String> = o.vcx.read(|cx| {
        let commits = view.read(cx).commits();
        commits.iter().take(2).map(|c| c.subject.clone()).collect()
    });
    assert_eq!(subjects, ["Count again", "The brand"]);

    press(&mut o.vcx, "down");
    press(&mut o.vcx, "enter");
    assert_eq!(o.item(), Some(Item::Git(GitPlace::Commit(before.clone()))));
    let view = commit_drawn(&mut o, &before);
    assert!(
        bounds(&mut o.vcx, "git-file-brand/.env").is_some(),
        "a credential file is named"
    );
    let said = o
        .vcx
        .read(|cx| format!("{:?}", view.read(cx).diff().unwrap()));
    assert!(!said.contains("never"), "and its lines are not read");

    press(&mut o.vcx, "escape");
    assert_eq!(o.item(), Some(Item::Git(GitPlace::History)));
    click(&mut o.vcx, leak(format!("git-commit-{}", short(&now))));
    assert_eq!(o.item(), Some(Item::Git(GitPlace::Commit(now.clone()))));
    commit_drawn(&mut o, &now);
    click(&mut o.vcx, leak(format!("git-parent-{}", short(&before))));
    assert_eq!(o.item(), Some(Item::Git(GitPlace::Commit(before))));
    click(&mut o.vcx, "git-back");
    assert_eq!(o.item(), Some(Item::Git(GitPlace::History)));
}

#[test]
fn older_commits_are_read_on_request_and_follow_the_first_page() {
    let (mut o, dir) = branded();
    for n in 0..52 {
        commit_files(
            &dir,
            &[("count.txt", &format!("{n}\n"))],
            &format!("Count {n}"),
        );
    }
    o.follow(tabs::Open::Git(GitPlace::History));
    pump(&mut o.vcx);
    let view: Entity<GitView> = o.view();
    let count = |o: &Open| o.vcx.read(|cx| view.read(cx).commits().len());
    let read = view.clone();
    pump_until(&mut o.vcx, "the first page is read", move |vcx| {
        vcx.read(|cx| read.read(cx).commits().len() == 50)
    });
    pump(&mut o.vcx);
    press(&mut o.vcx, "end");
    press(&mut o.vcx, "enter");
    let read = view.clone();
    pump_until(&mut o.vcx, "the next page is read", move |vcx| {
        vcx.read(|cx| read.read(cx).commits().len() > 50)
    });
    assert!(count(&o) >= 53);
    let next = o
        .vcx
        .read(|cx| view.read(cx).chosen().map(|c| c.subject.clone()));
    assert_eq!(next.as_deref(), Some("Count 1"));
    assert_eq!(o.item(), Some(Item::Git(GitPlace::History)));
}

#[test]
fn a_restored_commit_is_read_again_and_one_main_lacks_says_so() {
    let (mut o, dir) = branded();
    let kept = tempfile::tempdir().unwrap();
    o.vcx
        .update(|_, cx| cx.set_global(TabsFolder::at(kept.path().to_owned())));
    let now = head(&dir);
    let place = GitPlace::Commit(now.clone());
    o.follow(tabs::Open::Git(place.clone()));
    commit_drawn(&mut o, &now);

    o.vcx.update(|window, _| window.remove_window());
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the commit is drawn again", |vcx| {
        bounds(vcx, "git-summary").is_some()
    });
    assert_eq!(o.item(), Some(Item::Git(place)));

    let unknown = CommitId("0".repeat(40));
    o.follow(tabs::Open::Git(GitPlace::Commit(unknown)));
    pump_until(&mut o.vcx, "the refusal is drawn", |vcx| {
        bounds(vcx, "git-refused").is_some()
    });
    assert!(bounds(&mut o.vcx, "git-retry").is_some());
    click(&mut o.vcx, "git-back");
    let drawn = leak(format!("git-commit-{}", short(&now)));
    pump_until(&mut o.vcx, "the history is drawn", move |vcx| {
        bounds(vcx, drawn).is_some()
    });
}
