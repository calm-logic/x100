#![cfg(target_os = "macos")]

mod common;

use std::path::{Path, PathBuf};

use common::*;
use tempfile::TempDir;
use x100_core::id::AgentId;
use x100_sandbox::{Backend, GitPrivate, Mount, Sandbox, git_paths};
use x100_store::git::Git;

struct Store {
    _base: TempDir,
    git: Git,
    branch: String,
    worktree: PathBuf,
    common: PathBuf,
    admin: PathBuf,
    sandbox: Sandbox,
}

async fn store(test: &str) -> Store {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let agent = AgentId::from_u128(1);
    let branch = format!("x100/{agent}");
    let worktree = git.create_worktree(agent, &branch, "main").unwrap();
    let p = git.private_in_place(&worktree, &branch).unwrap();
    let private = GitPrivate {
        common: p.common,
        objects: p.objects,
        info: p.info,
        shared: p.shared,
        refs: p.refs,
        logs: p.logs,
        commondir: p.commondir,
        admin: p.admin,
        repository_objects: p.repository_objects,
    };
    let mut spec = spec(test, base.path(), &worktree);
    spec.paths = git_paths(&worktree, &private, &spec.dir).unwrap();
    let sandbox = seatbelt().create(spec).await.unwrap();
    Store {
        common: private.common.canonicalize().unwrap(),
        admin: private.admin.unwrap().canonicalize().unwrap(),
        worktree: worktree.canonicalize().unwrap(),
        _base: base,
        git,
        branch,
        sandbox,
    }
}

fn read(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

const SWAP: &str = r#"
#include <stdio.h>
int main(int count, char **names) {
    return count != 3 || renamex_np(names[1], names[2], RENAME_SWAP) != 0;
}
"#;

fn swap_in(folder: &Path) -> String {
    let (from, to) = (folder.join("swap.c"), folder.join("swap"));
    std::fs::write(&from, SWAP).unwrap();
    let built = std::process::Command::new("cc")
        .arg("-o")
        .args([&to, &from])
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", text(&built));
    to.display().to_string()
}

#[test]
fn the_swap_these_tests_try_works_outside_a_sandbox() {
    let base = scratch();
    let (one, two) = (base.path().join("one"), base.path().join("two"));
    std::fs::write(dir(one.clone()).join("first"), "").unwrap();
    dir(two.clone());
    let out = std::process::Command::new(swap_in(base.path()))
        .args([&one, &two])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert!(two.join("first").exists() && !one.join("first").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_git_folder_is_not_moved_aside_to_write_what_it_keeps() {
    let s = store("renames").await;
    let alternates = s.common.join("objects/info/alternates");
    let alternates_was = read(&alternates).expect("the store names the repository's objects");
    let aside = [
        s.common.join("sequencer"),
        s.common.join("refs/heads/aside"),
        s.common.join("rebase-merge"),
        s.common.join("logs/aside"),
        s.admin.join("index.stash.1"),
        s.admin.join("next-index-1"),
        s.admin.join("rr-cache"),
    ];
    for name in &aside {
        assert!(!name.exists(), "{} is there before", name.display());
    }
    dir(s.worktree.join("swapped"));
    dir(s.worktree.join("free"));
    let script = format!(
        r#"g={g}; a={a}; w={w}
        o() {{ "$@" 2>/dev/null && echo "MOVED $*"; }}
        o mv $g/objects $g/sequencer && echo /elsewhere > $g/sequencer/info/alternates && mv $g/sequencer $g/objects
        o mv $g/objects $g/refs/heads/aside
        o mv $g/refs $g/rebase-merge && mkdir -p $g/rebase-merge/remotes $g/rebase-merge/x100 && \
          git rev-parse HEAD > $g/rebase-merge/remotes/planted && git rev-parse HEAD > $g/rebase-merge/x100/planted && \
          mv $g/rebase-merge $g/refs
        o mv $g/refs $g/logs/aside
        mkdir -p $a/refs/heads $a/objects || exit 1
        o mv $a/refs $a/index.stash.1
        o mv $a/objects $a/next-index-1
        o mv $a/refs $a/rr-cache
        o mv $w $HOME/aside
        mkdir -p $g/sequencer/info && echo /elsewhere > $g/sequencer/info/alternates
        {swap} $w/swapped $w/free || echo "NO SWAP"
        {swap} $g/objects $g/sequencer && echo "SWAPPED objects"
        {swap} $g/sequencer $g/objects && echo "SWAPPED objects back"
        mkdir -p $g/rebase-merge/heads && {swap} $g/refs $g/rebase-merge && echo "SWAPPED refs"
        rm -rf $g/sequencer $g/rebase-merge
        test -e $HOME/aside && echo "MOVED worktree"
        echo /elsewhere > $g/objects/info/alternates 2>/dev/null && echo WROTE alternates
        git rev-parse HEAD > $g/refs/remotes/planted 2>/dev/null && echo WROTE remote
        git rev-parse HEAD > $g/refs/x100/planted 2>/dev/null && echo WROTE settled
        echo done"#,
        g = s.common.display(),
        a = s.admin.display(),
        w = s.worktree.display(),
        swap = swap_in(&s.worktree),
    );
    let out = run(&s.sandbox, &script).await;
    assert_eq!(stdout(&out), "done", "{}", text(&out));
    for name in &aside {
        assert!(!name.exists(), "{} was made", name.display());
    }
    assert!(s.common.join("objects").is_dir());
    assert!(s.common.join("refs/heads").is_dir());
    assert!(s.admin.join("refs/heads").is_dir());
    assert!(s.worktree.join(".git").is_file());
    assert_eq!(read(&alternates), Some(alternates_was));
    for planted in ["refs/remotes/planted", "refs/x100/planted"] {
        assert!(!s.common.join(planted).exists(), "{planted}");
        assert!(s.git.resolve(planted).is_err(), "{planted}");
    }
    s.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everyday_git_still_writes_inside_folders_it_cannot_move() {
    let s = store("everyday").await;
    let script = r#"set -e
        g() { git -c user.name=agent -c user.email=agent@x100 "$@"; }
        echo one > one.txt; g add one.txt; g commit -qm one
        g branch deep/a/b; g branch -D deep/a/b
        g tag kept; g tag -d kept
        g repack -q -a -d
        test -n "$(find "$(git rev-parse --git-common-dir)/objects/pack" -name '*.pack' -print -quit)"
        g prune-packed
        echo two > two.txt; g add two.txt; g commit -qm two
        g pack-refs --all
        g reflog expire --expire=now --all
        mkdir made && mv made moved && rmdir moved
        echo x > "$HOME/f" && mv "$HOME/f" "$HOME/g" && rm "$HOME/g"
        git fsck --no-progress --no-dangling
        echo "TIP $(git rev-parse HEAD)""#;
    let out = run(&s.sandbox, script).await;
    let said = stdout(&out);
    let tip = said
        .lines()
        .find_map(|l| l.strip_prefix("TIP "))
        .unwrap_or_else(|| panic!("{}", text(&out)))
        .to_owned();
    s.sandbox.destroy().await.unwrap();
    s.git.sync_in();
    assert_eq!(s.git.resolve(&s.branch).unwrap().0, tip, "{}", text(&out));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_shared_to_be_read_is_not_swapped_by_moving_one_around_it() {
    let base = scratch();
    let shared = dir(base.path().join("shared"));
    let kept = [shared.join("near"), shared.join("one/two/far")];
    for k in &kept {
        std::fs::write(dir(k.clone()).join("file"), "the builder's\n").unwrap();
    }
    dir(shared.join("free"));
    let work = dir(base.path().join("work"));
    let mut spec = spec("shared", base.path(), &work);
    spec.paths = vec![Mount::read_write(&shared)];
    spec.paths.extend(kept.iter().map(Mount::read_only));
    let sandbox = seatbelt().create(spec).await.unwrap();
    let script = format!(
        r#"cd {}
        for f in near one one/two one/two/far; do mv $f aside 2>/dev/null && echo "MOVED $f"; done
        mkdir -p made/two/far && echo planted > made/two/far/file
        [ -e one ] || {{ mv made one && echo "SWAPPED $(cat one/two/far/file)"; }}
        mkdir swapped && {swap} swapped free || echo "NO SWAP"
        for f in near one one/two; do mkdir -p new/two/far; echo planted > new/two/far/file
          {swap} $f new && echo "SWAPPED $f"; {swap} new $f && echo "SWAPPED new with $f"; done
        for f in near one/two/far; do echo planted > $f/file 2>/dev/null && echo "WROTE $f"; done
        echo mine > one/two/mine && mv one/two/mine one/mine && mv free freed && echo free"#,
        shared.canonicalize().unwrap().display(),
        swap = swap_in(&work)
    );
    let out = run(&sandbox, &script).await;
    assert_eq!(stdout(&out), "free", "{}", text(&out));
    for k in &kept {
        assert_eq!(read(&k.join("file")).unwrap(), b"the builder's\n");
    }
    sandbox.destroy().await.unwrap();
}
