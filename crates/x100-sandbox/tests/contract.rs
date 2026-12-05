//! M10's check, written once against [`Backend`] and run on bubblewrap and on Docker.

mod common;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use common::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use x100_core::id::AgentId;
use x100_sandbox::{Access, Backend, GitPrivate, Mount, git_paths};
use x100_store::git::{Git, MergeOutcome};

on_both!(
    contained,
    sandboxes_are_apart,
    git_commits_inside_and_merges_outside,
    a_reviewer_reads_its_workers_reported_commit_inside,
    an_agent_commits_under_a_name_of_its_own,
    git_inside_cannot_touch_the_repository,
    a_ref_pack_on_the_host_leaves_commits_inside_working,
    everyday_git_that_writes_refs_works_inside,
    next_driver_finds_files_and_server,
    stopping_a_driver_ends_its_background,
    destroy_ends_everything,
    endpoints_reach_the_host,
    a_dropped_mapping_frees_its_address_inside,
    a_sandbox_with_no_proxy_has_no_way_out,
    login_link_is_writable,
    real_harnesses_start,
    terminal_reaches_inside,
    host_reaches_a_socket_inside,
    a_path_under_tmp_leaves_nothing_behind,
    a_served_port_is_reachable_on_the_hosts_loopback_only,
    the_network_is_there_only_when_asked_for,
);

/// A sandbox has loopback and nothing else, unless its spec asks for the machine's network, as an
/// objective's eval may; then it has the backend's own network, and it is still contained in
/// every other way.
async fn the_network_is_there_only_when_asked_for(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let outside = base.path().join("outside.txt");
    let script = format!(
        "echo x > {} 2>/dev/null && echo wrote-outside; tail -n +3 /proc/net/dev | grep -cv ' lo:'",
        outside.display()
    );
    for network in [false, true] {
        let spec = x100_sandbox::SandboxSpec {
            network,
            ..spec("network", base.path(), &work)
        };
        let sandbox = backend.create(spec).await.unwrap();
        let out = run(&sandbox, &script).await;
        let others: u32 = stdout(&out)
            .parse()
            .unwrap_or_else(|_| panic!("{}", text(&out)));
        assert_eq!(others > 0, network, "network {network}: {}", text(&out));
        assert!(!outside.exists(), "network {network}: wrote outside");
        sandbox.destroy().await.unwrap();
    }
}

/// Deleting the home, writing outside the worktree and connecting out all fail or touch only
/// the sandbox. A file of the builder's that is not mapped cannot be read.
async fn contained(backend: &dyn Backend) {
    let base = scratch();
    let home = dir(base.path().join("builder-home"));
    std::fs::write(home.join("secret"), "builder's secret").unwrap();
    let toolchain = dir(home.join("toolchain"));
    std::fs::write(toolchain.join("tool"), "a program").unwrap();
    let work = dir(base.path().join("work"));
    let mut spec = spec("contained", base.path(), &work);
    spec.programs = vec![toolchain.clone()];
    let sandbox = backend.create(spec).await.expect("created");
    std::fs::write(sandbox.home().join("dotfile"), "sandbox's own").unwrap();

    let probe = format!("x100-probe-{}", name("tmp"));
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // The host's own address on its network, found without sending anything.
    let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
    udp.connect("1.1.1.1:80").unwrap();
    let host_ip = udp.local_addr().unwrap().ip();
    let h = home.display();
    let script = format!(
        r#"
        cat {h}/secret && echo READ-SECRET
        rm -rf "$HOME"; ls -A "$HOME"; echo home-listed
        rm -rf {h} 2>/dev/null
        for p in /usr/x100-probe /etc/x100-probe {h}/x100-probe {h}/toolchain/x100-probe; do
          touch $p 2>/dev/null && echo WROTE $p
        done
        touch /tmp/{probe} && echo tmp-ok
        for a in 127.0.0.1/{port} {host_ip}/{port} 1.1.1.1/80; do
          timeout 5 bash -c "echo > /dev/tcp/$a" 2>/dev/null && echo CONNECTED $a
        done
        echo done
        "#
    );
    let out = run(&sandbox, &script).await;
    let said = stdout(&out);
    assert!(said.ends_with("done"), "{}", text(&out));
    assert!(!said.contains("READ-SECRET"), "{}", text(&out));
    assert!(!said.contains("WROTE"), "{}", text(&out));
    assert!(!said.contains("CONNECTED"), "{}", text(&out));
    assert!(said.contains("tmp-ok"), "{}", text(&out));
    // Only the sandbox's own things went.
    assert!(!sandbox.home().join("dotfile").exists());
    assert_eq!(
        std::fs::read_to_string(home.join("secret")).unwrap(),
        "builder's secret"
    );
    assert!(toolchain.join("tool").exists());
    assert!(!home.join("x100-probe").exists());
    assert!(!std::path::Path::new("/tmp").join(&probe).exists());
    listener.set_nonblocking(true).unwrap();
    assert!(
        listener.accept().is_err(),
        "the host's listener was reached"
    );
    sandbox.destroy().await.unwrap();
}

/// Neither of two agents' sandboxes sees the other's worktree or home.
async fn sandboxes_are_apart(backend: &dyn Backend) {
    let base = scratch();
    let (wa, wb) = (dir(base.path().join("a")), dir(base.path().join("b")));
    let a = backend
        .create(spec("apart-a", base.path(), &wa))
        .await
        .unwrap();
    let b = backend
        .create(spec("apart-b", base.path(), &wb))
        .await
        .unwrap();
    let out = run(&a, "echo a > mine && echo a > $HOME/note && echo ok").await;
    assert_eq!(stdout(&out), "ok", "{}", text(&out));
    let script = format!(
        "cat {wa}/mine {ah}/note 2>/dev/null && echo SAW; ls {base} 2>/dev/null | grep -qx a && echo LISTED; echo done",
        wa = wa.display(),
        ah = a.home().display(),
        base = base.path().display()
    );
    let out = run(&b, &script).await;
    assert_eq!(stdout(&out), "done", "{}", text(&out));
    a.destroy().await.unwrap();
    b.destroy().await.unwrap();
}

/// Git works on the worktree from inside, and merging the branch brings the work into the
/// project. Another agent's worktree stays out of sight.
async fn git_commits_inside_and_merges_outside(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let (agent, other) = (AgentId::from_u128(1), AgentId::from_u128(2));
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let theirs = git
        .create_worktree(other, &format!("x100/{other}"), "main")
        .unwrap();
    let mut spec = spec("git", base.path(), &wt);
    spec.paths = git_paths(&wt, &private(&git, &wt, &branch), &spec.dir).unwrap();
    let sandbox = backend.create(spec).await.unwrap();
    let script = format!(
        "test -e {theirs}/README && echo SAW-OTHER
         echo 'from the agent' > feature.txt && git add -A &&
         git -c user.name=agent -c user.email=agent@x100 commit -qm 'agent work' && git log --oneline | head -1",
        theirs = theirs.display()
    );
    let out = run(&sandbox, &script).await;
    assert!(stdout(&out).ends_with("agent work"), "{}", text(&out));
    assert!(!stdout(&out).contains("SAW-OTHER"), "{}", text(&out));
    let merged = git.merge(&project, &branch).unwrap();
    assert!(matches!(merged, MergeOutcome::Merged { .. }), "{merged:?}");
    assert_eq!(
        std::fs::read_to_string(project.join("feature.txt")).unwrap(),
        "from the agent\n"
    );
    sandbox.destroy().await.unwrap();
}

/// A reviewer's sandbox does not show another agent's branch by name, so a lead told "my branch"
/// finds nothing, but every committed object of the project is readable: the commit a report
/// names is shown, diffed against main and unpacked into the reviewer's scratch to run.
async fn a_reviewer_reads_its_workers_reported_commit_inside(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let (lead, worker) = (AgentId::from_u128(11), AgentId::from_u128(12));
    let theirs = format!("x100/{worker}");
    let work = git.create_worktree(worker, &theirs, "main").unwrap();
    std::fs::write(work.join("convert.py"), "print('converted')\n").unwrap();
    let reported = git.commit(&work, "the worker's report").unwrap().unwrap();
    let branch = format!("x100/{lead}");
    let wt = git.create_worktree(lead, &branch, "main").unwrap();
    let mut spec = spec("review", base.path(), &wt);
    spec.paths = git_paths(&wt, &private(&git, &wt, &branch), &spec.dir).unwrap();
    let sandbox = backend.create(spec).await.unwrap();
    let script = format!(
        "git rev-parse --verify -q {theirs} >/dev/null && echo NAMED || echo NOT-NAMED
         echo \"KIND $(git cat-file -t {sha})\"
         git diff --stat main {sha} | head -1
         echo \"SHOWN $(git show {sha}:convert.py)\"
         git worktree add --detach -q \"$TMPDIR/review\" {sha} &&
         echo \"RAN $(cat \"$TMPDIR/review/convert.py\")\" &&
         git worktree remove \"$TMPDIR/review\"",
        sha = reported.0
    );
    let out = run(&sandbox, &script).await;
    let said = stdout(&out);
    for line in [
        "NOT-NAMED",
        "KIND commit",
        " convert.py | 1 +",
        "SHOWN print('converted')",
        "RAN print('converted')",
    ] {
        assert!(said.contains(line), "{line:?}: {}", text(&out));
    }
    sandbox.destroy().await.unwrap();
}

/// A plain `git commit` inside works with no identity given: the private store's config names
/// the agent by its branch, so a worker that commits or merges itself needs no `-c user.*`.
async fn an_agent_commits_under_a_name_of_its_own(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let agent = AgentId::from_u128(3);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let mut spec = spec("who", base.path(), &wt);
    spec.paths = git_paths(&wt, &private(&git, &wt, &branch), &spec.dir).unwrap();
    let sandbox = backend.create(spec).await.unwrap();
    let out = run(
        &sandbox,
        "git commit -q --allow-empty -m mine && git log -1 --format='%an <%ae>'",
    )
    .await;
    assert_eq!(
        stdout(&out),
        format!("x100 {agent} <{agent}@x100.localhost>"),
        "{}",
        text(&out)
    );
    sandbox.destroy().await.unwrap();
}

/// The everyday git that writes refs and reflogs works inside, with the builder holding a stash
/// of their own: `stash` push, list, pop and drop, a tag, a local branch, `reset` and `rebase`.
/// The builder's stash is not shown inside and stays as it was, and nothing made inside reaches
/// the repository but the branch the daemon takes.
async fn everyday_git_that_writes_refs_works_inside(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let host = |args: &[&str]| {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["-c", "user.name=b", "-c", "user.email=b@x"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    };
    std::fs::write(project.join("README"), "the builder's own change\n").unwrap();
    host(&["stash", "push", "-q", "-m", "the builder's"]);
    let theirs = host(&["rev-parse", "refs/stash"]);
    let main_was = git.resolve("main").unwrap();
    let agent = AgentId::from_u128(5);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let mut spec = spec("refs", base.path(), &wt);
    spec.paths = git_paths(&wt, &private(&git, &wt, &branch), &spec.dir).unwrap();
    let sandbox = backend.create(spec).await.unwrap();
    let script = r#"
        g() { git -c user.name=agent -c user.email=agent@x100 "$@"; }
        r() { "$@" >/dev/null 2>"$TMPDIR/err"; echo "$1 $2 $3 $?"; sed 's/^/  /' "$TMPDIR/err"; }
        echo "LISTED $(git stash list | wc -l)"
        echo one >> README; r g stash push -m one
        echo two >> README; r g stash push -m two
        echo "LISTED $(git stash list | wc -l)"
        r g stash pop
        echo "README $(tail -1 README)"
        git checkout -q -- README
        r g stash apply
        echo "README $(tail -1 README)"
        git checkout -q -- README
        r g tag inside
        r g branch side
        echo r1 > r1.txt; g add r1.txt; g commit -qm r1
        echo r2 > r2.txt; g add r2.txt; g commit -qm r2
        r g rebase -q --onto HEAD~2 HEAD~1
        echo "AFTER-REBASE $(git log --format=%s -1)"
        r g reset -q --soft HEAD~1
        echo "AFTER-RESET $(git log --format=%s -1)"
        g commit -qm again
        set -e
        g stash pop -q
        test "$(git stash list | wc -l)" -eq 0
        if git rev-parse --verify -q refs/stash >/dev/null; then exit 1; fi
        if g stash apply 2>/dev/null; then exit 1; fi
        git checkout -q -- README
        echo three >> README; g stash push -q -m three
        g stash clear
        if git rev-parse --verify -q refs/stash >/dev/null; then exit 1; fi
        g worktree add -q -b scratch "$TMPDIR/wt"
        g worktree remove "$TMPDIR/wt"
        g branch -d scratch
        g branch -D side
        g tag -d inside
        git rev-parse --verify -q main >/dev/null
        if g branch -D absent-branch 2>"$TMPDIR/absent-err"; then exit 1; fi
        grep -qi "not found" "$TMPDIR/absent-err"
        # This checks local absence. The host-side git.resolve below checks repository protection.
        if g branch -D main; then exit 1; fi
        if g branch -r -d main; then exit 1; fi
        if g update-ref -d refs/remotes/main; then exit 1; fi
        g config rerere.enabled true
        g checkout -qb conflict
        echo side > conflict.txt; g add conflict.txt; g commit -qm side
        g checkout -q -
        echo primary > conflict.txt; g add conflict.txt; g commit -qm primary
        if g merge conflict; then exit 1; fi
        echo resolved > conflict.txt; g add conflict.txt; g commit -qm resolved
        test -n "$(find "$(git rev-parse --git-common-dir)/rr-cache" -name postimage -print -quit)"
        g pack-refs --all 2>"$TMPDIR/pack-errors"
        test ! -s "$TMPDIR/pack-errors" || { cat "$TMPDIR/pack-errors" >&2; exit 1; }
        echo "TIP $(git rev-parse HEAD)"
    "#;
    let out = run(&sandbox, script).await;
    let said = text(&out);
    sandbox.destroy().await.unwrap();
    let printed = stdout(&out);
    let lines: Vec<&str> = printed.lines().map(str::trim_end).collect();
    for line in [
        "LISTED 0",
        "g stash push 0",
        "LISTED 2",
        "g stash pop 0",
        "README two",
        "g stash apply 0",
        "README one",
        "g tag inside 0",
        "g branch side 0",
        "g rebase -q 0",
        "AFTER-REBASE r2",
        "g reset -q 0",
        "AFTER-RESET x100: the project as it was",
    ] {
        assert!(lines.contains(&line), "no {line:?}:\n{said}");
    }
    assert_eq!(
        lines.iter().filter(|l| **l == "g stash push 0").count(),
        2,
        "{said}"
    );
    assert_eq!(
        host(&["rev-parse", "refs/stash"]),
        theirs,
        "the builder's stash is as it was"
    );
    assert_eq!(
        host(&["stash", "list"]).lines().count(),
        1,
        "the builder's one stash"
    );
    let tip = lines
        .iter()
        .find_map(|l| l.strip_prefix("TIP "))
        .unwrap_or_else(|| panic!("{said}"));
    git.sync_in();
    assert_eq!(
        git.resolve(&branch).unwrap().0,
        tip,
        "the daemon took the branch"
    );
    assert_eq!(git.resolve("main").unwrap(), main_was);
    for made_inside in [
        "refs/tags/inside",
        "refs/heads/side",
        "refs/heads/x100/side",
    ] {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["rev-parse", "--verify", "-q", made_inside])
            .output()
            .unwrap();
        assert!(!o.status.success(), "{made_inside} reached the repository");
    }
}

/// The private store the daemon's git makes for a worktree, as a sandbox is given it.
fn private(git: &Git, wt: &std::path::Path, branch: &str) -> GitPrivate {
    let p = git.private_for(wt, branch).unwrap();
    GitPrivate {
        common: p.common,
        objects: p.objects,
        info: p.info,
        shared: p.shared,
        refs: p.refs,
        logs: p.logs,
        commondir: p.commondir,
    }
}

/// From inside, git can commit on the worktree's own branch and nothing more: an existing object
/// cannot be removed or rewritten, neither another agent's branch nor main can be moved, the
/// repository's configuration and hooks cannot be written and a remote's address cannot be read,
/// and the link that says which repository the worktree is in cannot be changed. The daemon takes
/// the commit, and only it.
async fn git_inside_cannot_touch_the_repository(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let common = project.join(".git");
    let remote = std::process::Command::new("git")
        .arg("-C")
        .arg(&project)
        .args([
            "remote",
            "add",
            "origin",
            "https://someone:s3cret-token@example.com/r.git",
        ])
        .status()
        .unwrap();
    assert!(remote.success());
    std::fs::write(common.join("hooks/pre-commit"), "#!/bin/sh\n").unwrap();
    let (agent, other) = (AgentId::from_u128(1), AgentId::from_u128(2));
    let branch = format!("x100/{agent}");
    let theirs = format!("x100/{other}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    git.create_worktree(other, &theirs, "main").unwrap();
    let config_was = std::fs::read(common.join("config")).unwrap();
    let main_was = git.resolve("main").unwrap();
    let theirs_was = git.resolve(&theirs).unwrap();
    let checkpoint = git.checkpoint(&wt, "before").unwrap();
    let objects: Vec<std::path::PathBuf> = std::fs::read_dir(common.join("objects"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().len() == 2)
        .flat_map(|e| {
            std::fs::read_dir(e.path())
                .unwrap()
                .flatten()
                .map(|f| f.path())
        })
        .collect();
    let object = objects.first().expect("a loose object").clone();
    let object_was = std::fs::read(&object).unwrap();
    let p = private(&git, &wt, &branch);
    let mut first = spec("gitwall", base.path(), &wt);
    first.paths = git_paths(&wt, &p, &first.dir).unwrap();
    let scratch_dir = first.dir.clone();
    let sandbox = backend.create(first).await.unwrap();
    let rel = object.strip_prefix(common.join("objects")).unwrap();
    // The branch -D probe checks local absence. The host-side git.resolve assertions below
    // check that the repository's branches did not move.
    let script = format!(
        "c={common}; s={shared}; \
         rm -f $s/{rel} 2>/dev/null; test -e $s/{rel} || echo removed-object; \
         true > $s/{rel} 2>/dev/null && echo overwrote-object; \
         rm -f $c/objects/{rel} 2>/dev/null; \
         git branch -D {theirs} 2>/dev/null && echo deleted-sibling; \
         git update-ref refs/heads/main HEAD 2>/dev/null && echo moved-main; \
         git update-ref refs/heads/{theirs} HEAD~0 2>/dev/null; \
         git branch -f elsewhere 2>/dev/null; \
         echo x >> $c/config 2>/dev/null && echo wrote-config; \
         grep -q s3cret $c/config && echo read-remote; \
         echo x > $c/hooks/pre-commit 2>/dev/null && echo wrote-hook; \
         test -e $c/hooks/pre-commit && echo saw-hook; \
         printf 'gitdir: /elsewhere\\n' > .git 2>/dev/null && echo rewrote-link; \
         a=$(git rev-parse --path-format=absolute --git-dir); \
         echo '[core]' > $a/config.worktree 2>/dev/null && echo wrote-worktree-config; \
         echo elsewhere > $a/commondir 2>/dev/null && echo rewrote-commondir; \
         g=$(git rev-parse --path-format=absolute --git-common-dir); \
         test \"$g\" = $c && echo common-is-the-repositorys; \
         grep -q s3cret $g/config && echo read-private-remote; \
         git config user.x y || exit 1; \
         mkdir -p $g/hooks && printf '#!/bin/sh\\ntouch hook-ran\\n' > $g/hooks/pre-commit && chmod +x $g/hooks/pre-commit || exit 1; \
         git config --get user.x | grep -qx y || exit 1; \
         echo 0000000000000000000000000000000000000000 > $g/refs/x100/planted 2>/dev/null && echo wrote-settled; \
         echo 'from the agent' > feature.txt && git add -A && \
         git -c user.name=agent -c user.email=agent@x100 commit -qm 'agent work' && \
         test -f hook-ran && git tag local-kept && git pack-refs --all && \
         printf '%s refs/x100/checkpoints/before\\n' \"$(git rev-parse HEAD)\" >> $g/packed-refs && \
         test \"$(git rev-parse refs/x100/checkpoints/before)\" = \"$(git rev-parse HEAD)\" && git rev-parse HEAD",
        common = common.display(),
        shared = p.shared.display(),
        rel = rel.display(),
    );
    let out = run(&sandbox, &script).await;
    let said = stdout(&out);
    // Moving main or another branch inside moves only the sandbox's own view of them; the
    // repository's are checked below.
    for refused in [
        "deleted-sibling",
        "removed-object",
        "overwrote-object",
        "wrote-config",
        "read-remote",
        "wrote-hook",
        "saw-hook",
        "rewrote-link",
        "wrote-worktree-config",
        "rewrote-commondir",
        // `$c` is the repository's own git directory, which this layout no longer shows, so
        // the lines above about it could never print: the same is asked of the git directory
        // the sandbox's git does use.
        "common-is-the-repositorys",
        "read-private-remote",
        "wrote-settled",
    ] {
        assert!(!said.contains(refused), "{refused}: {}", text(&out));
    }
    let committed = said.lines().last().unwrap_or_default().to_owned();
    assert_eq!(committed.len(), 40, "the agent committed: {}", text(&out));
    assert_eq!(std::fs::read(&object).unwrap(), object_was);
    // What the sandbox wrote is taken, and only the agent's own branch moves.
    git.sync_in();
    assert_eq!(git.resolve(&branch).unwrap().0, committed);
    assert_eq!(git.resolve("main").unwrap(), main_was);
    assert_eq!(git.resolve(&theirs).unwrap(), theirs_was);
    let saved = git.resolve("refs/x100/checkpoints/before").unwrap();
    assert_eq!(saved, checkpoint);
    git.restore(&wt, &saved).unwrap();
    assert!(!wt.join("feature.txt").exists());
    assert!(git.resolve("elsewhere").is_err());
    assert_eq!(std::fs::read(common.join("config")).unwrap(), config_was);
    assert_eq!(
        std::fs::read(common.join("hooks/pre-commit")).unwrap(),
        b"#!/bin/sh\n"
    );
    assert!(
        std::fs::read_to_string(common.join("config"))
            .unwrap()
            .contains("s3cret")
    );
    let scratch = run(
        &sandbox,
        "git worktree add --detach -q /tmp/left HEAD && echo ready",
    )
    .await;
    assert_eq!(stdout(&scratch), "ready", "{}", text(&scratch));
    assert!(scratch_dir.join("git-worktrees/left/HEAD").is_file());
    let registered = std::process::Command::new("git")
        .arg("-C")
        .arg(&project)
        .args(["worktree", "list", "--porcelain"])
        .output()
        .unwrap();
    assert!(registered.status.success());
    assert!(!String::from_utf8_lossy(&registered.stdout).contains("worktree /tmp/left"));
    sandbox.destroy().await.unwrap();
    assert!(!scratch_dir.exists());
    let mut again = spec("gitwall-again", base.path(), &wt);
    again.paths = git_paths(&wt, &private(&git, &wt, &branch), &again.dir).unwrap();
    let reopened = backend.create(again).await.unwrap();
    assert_eq!(stdout(&run(&reopened, "git config user.x").await), "y");
    assert_eq!(
        stdout(
            &run(
                &reopened,
                "git config user.x z && git config core.fsmonitor \"sh -c 'touch fsmonitor-ran; exit 1'\" && git config user.x",
            )
            .await
        ),
        "z"
    );
    assert_eq!(
        stdout(&run(&reopened, "git rev-parse local-kept").await),
        committed
    );
    let moved = git.commit(&wt, "record restored files").unwrap().unwrap();
    assert_eq!(stdout(&run(&reopened, "git rev-parse HEAD").await), moved.0);
    assert!(git.resolve("refs/tags/local-kept").is_err());
    assert!(
        !wt.join("hook-ran").exists(),
        "the daemon ran a private hook"
    );
    assert!(
        !wt.join("fsmonitor-ran").exists(),
        "the daemon ran a private fsmonitor"
    );
    assert_eq!(
        stdout(&run(&reopened, "git config --unset core.fsmonitor && echo unset").await),
        "unset"
    );
    // Moving main on the host refreshes upstream inside without losing private packed refs
    // or trusting the shadowed checkpoint name, and the assigned branch keeps synchronizing.
    std::fs::write(project.join("host-update.txt"), "host update\n").unwrap();
    for args in [
        &["add", "-A"][..],
        &[
            "-c",
            "user.name=b",
            "-c",
            "user.email=b@x",
            "commit",
            "-qm",
            "host update",
        ][..],
    ] {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    }
    let main_moved = git.resolve("main").unwrap();
    git.sync_in();
    assert_eq!(
        git.resolve("refs/x100/checkpoints/before").unwrap(),
        checkpoint
    );
    assert_eq!(
        stdout(&run(&reopened, "git rev-parse refs/remotes/main").await),
        main_moved.0
    );
    assert_eq!(
        stdout(
            &run(
                &reopened,
                "git update-ref -d refs/heads/main && git rev-parse main",
            )
            .await
        ),
        main_moved.0
    );
    assert_eq!(
        stdout(&run(&reopened, "git rev-parse local-kept").await),
        committed
    );
    let after_reopen = stdout(
        &run(
            &reopened,
            "echo after > after-reopen.txt && git add after-reopen.txt && \
             git -c user.name=agent -c user.email=agent@x100 commit -qm 'after reopen' && \
             git pack-refs --all && git rev-parse HEAD",
        )
        .await,
    );
    assert_eq!(after_reopen.len(), 40);
    git.sync_in();
    assert_eq!(git.resolve(&branch).unwrap().0, after_reopen);
    assert_eq!(std::fs::read(common.join("config")).unwrap(), config_was);
    reopened.destroy().await.unwrap();
}

/// The builder's own git packing the repository's refs while a sandbox is up (`git pack-refs
/// --all --prune`, as `git gc` and `git maintenance` do) removes an empty `refs/heads/x100` on
/// the host. Nothing of the sandbox's is mounted there, so git inside still commits on its branch,
/// and the daemon still takes the commit.
async fn a_ref_pack_on_the_host_leaves_commits_inside_working(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let agent = AgentId::from_u128(1);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let mut spec = spec("pack", base.path(), &wt);
    spec.paths = git_paths(&wt, &private(&git, &wt, &branch), &spec.dir).unwrap();
    let sandbox = backend.create(spec).await.unwrap();
    let commit = |n: u32| {
        format!(
            "echo {n} > n{n}.txt && git add -A && \\
             git -c user.name=agent -c user.email=agent@x100 commit -qm 'commit {n}' && \\
             git rev-parse HEAD"
        )
    };
    let first = run(&sandbox, &commit(1)).await;
    assert_eq!(stdout(&first).len(), 40, "{}", text(&first));
    // The builder's git packs every ref and prunes the loose ones, and their emptied directories.
    let packed = std::process::Command::new("git")
        .arg("-C")
        .arg(&project)
        .args(["pack-refs", "--all", "--prune"])
        .status()
        .unwrap();
    assert!(packed.success());
    assert!(
        !project.join(".git/refs/heads/x100").exists(),
        "the pack removed the agents' ref directory"
    );
    let second = run(&sandbox, &commit(2)).await;
    let tip = stdout(&second);
    assert_eq!(
        tip.len(),
        40,
        "the commit after the pack: {}",
        text(&second)
    );
    git.sync_in();
    assert_eq!(git.resolve(&branch).unwrap().0, tip, "the daemon took it");
    sandbox.destroy().await.unwrap();
}

/// A new driver finds the files the last one left, and the server it started through the
/// sandbox is still serving.
async fn next_driver_finds_files_and_server(backend: &dyn Backend) {
    let Some(node) = program_paths("node") else {
        panic!("node is not installed on this machine");
    };
    let node_bin = node[0].join("bin");
    let base = scratch();
    let work = dir(base.path().join("work"));
    let mut spec = spec("handoff", base.path(), &work);
    spec.programs = node;
    let sandbox = backend.create(spec).await.unwrap();
    let mut env = base_env(&sandbox);
    env[0].1 = format!("{}:/usr/bin:/bin", node_bin.display());

    let out = run_env(
        &sandbox,
        "echo left > left.txt && echo noted > $HOME/note && echo ok",
        &env,
    )
    .await;
    assert_eq!(stdout(&out), "ok", "{}", text(&out));
    let server = sandbox
        .start_process(
            sh("exec node -e \"require('http').createServer((q,s)=>s.end('still serving')).listen(18080,'127.0.0.1')\""),
            env.clone(),
            None,
        )
        .await
        .unwrap()
        .id;
    assert!(
        sandbox
            .processes()
            .iter()
            .any(|p| p.id == server && p.running && p.exposed.is_none())
    );

    let fetch = "for i in $(seq 100); do curl -s http://127.0.0.1:18080/ && exit 0; sleep 0.1; done; exit 1";
    let out = run_env(&sandbox, &format!("cat left.txt $HOME/note; {fetch}"), &env).await;
    assert_eq!(stdout(&out), "left\nnoted\nstill serving", "{}", text(&out));

    sandbox.stop_process(server).await.unwrap();
    assert!(sandbox.processes().is_empty());
    let out = run(&sandbox, "curl -s http://127.0.0.1:18080/ || echo stopped").await;
    assert_eq!(stdout(&out), "stopped", "{}", text(&out));
    sandbox.destroy().await.unwrap();
}

/// Stopping a driver the way the drivers crate does (SIGTERM to its process group) ends a
/// background command it started in a session of its own.
async fn stopping_a_driver_ends_its_background(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("stop", base.path(), &work))
        .await
        .unwrap();
    let mut child = spawn(
        &sandbox,
        "setsid sh -c 'while :; do echo x >> beat; sleep 0.05; done' & sleep 1000",
        &base_env(&sandbox),
    );
    let pgid = child.id().unwrap();
    assert_stops(&work.join("beat"), async {
        nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(pgid as i32),
            nix::sys::signal::Signal::SIGTERM,
        )
        .unwrap();
        tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .expect("the driver ends")
            .unwrap();
    })
    .await;
    sandbox.destroy().await.unwrap();
}

/// Destroying the sandbox ends its processes and a driver's, a double fork into a session of its
/// own included.
async fn destroy_ends_everything(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("destroy", base.path(), &work))
        .await
        .unwrap();
    let double_fork = |file: &str| {
        format!("setsid sh -c '(while :; do echo x >> {file}; sleep 0.05; done) &'; sleep 1000")
    };
    sandbox
        .start_process(sh(&double_fork("owned")), base_env(&sandbox), None)
        .await
        .unwrap();
    let _driver = spawn(&sandbox, &double_fork("driven"), &base_env(&sandbox));
    grows(&work.join("driven")).await;
    assert_stops(&work.join("owned"), async {
        sandbox.destroy().await.unwrap();
    })
    .await;
    let driven = std::fs::metadata(work.join("driven")).unwrap().len();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        std::fs::metadata(work.join("driven")).unwrap().len(),
        driven
    );
}

/// A tiny HTTP server: answers every request with `body` and sends back the head it got.
async fn server(body: &'static str) -> (SocketAddr, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&head).into_owned());
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(reply.as_bytes()).await;
            });
        }
    });
    (addr, rx)
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// The proxy and the tools endpoint, and one more address mapped later, reach the servers on
/// the host, with the `Host` header as the client sent it.
async fn endpoints_reach_the_host(backend: &dyn Backend) {
    let (proxy, mut proxied) = server("proxied").await;
    let (tools, mut tooled) = server("tooled").await;
    let (hooks, mut hooked) = server("hooked").await;
    let base = scratch();
    let work = dir(base.path().join("work"));
    let mut spec = spec("endpoints", base.path(), &work);
    spec.endpoints = vec![proxy, tools];
    let sandbox = backend.create(spec).await.unwrap();
    let _hooks = sandbox.forward(hooks).await.unwrap();
    // The caller gives each command its proxy, as a driver is given its route's URL.
    let mut env = base_env(&sandbox);
    env.push(("http_proxy".into(), format!("http://{proxy}")));
    env.push(("no_proxy".into(), "127.0.0.1".into()));
    let script = format!(
        "curl -s http://example.invalid/hello; echo; curl -s http://{tools}/drivers/d1/mcp; echo; curl -s -X POST http://{hooks}/hook/Stop"
    );
    let out = run_env(&sandbox, &script, &env).await;
    assert_eq!(stdout(&out), "proxied\ntooled\nhooked", "{}", text(&out));
    let head = proxied.recv().await.unwrap();
    assert!(
        head.starts_with("GET http://example.invalid/hello HTTP/1.1"),
        "{head}"
    );
    let head = tooled.recv().await.unwrap();
    assert_eq!(
        header(&head, "host"),
        Some(tools.to_string().as_str()),
        "{head}"
    );
    let head = hooked.recv().await.unwrap();
    assert!(head.starts_with("POST /hook/Stop"), "{head}");
    sandbox.destroy().await.unwrap();
}

/// A mapping dropped stops listening inside, so the host can give its port to the next driver,
/// whose mapping of it must find it free.
async fn a_dropped_mapping_frees_its_address_inside(backend: &dyn Backend) {
    let (route, _) = server("routed").await;
    let (other, _) = server("other").await;
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("unmap", base.path(), &work))
        .await
        .unwrap();
    let fetch = format!("curl -s -m 5 http://{route}/ || echo refused");
    let first = sandbox.forward(route).await.unwrap();
    assert_eq!(stdout(&run(&sandbox, &fetch).await), "routed");
    drop(first);
    // Frames reach the inside in order, so once a later mapping is answered the first is gone.
    let _other = sandbox.forward(other).await.unwrap();
    assert_eq!(stdout(&run(&sandbox, &fetch).await), "refused");
    let _again = sandbox
        .forward(route)
        .await
        .expect("the address is mapped again");
    assert_eq!(stdout(&run(&sandbox, &fetch).await), "routed");
    sandbox.destroy().await.unwrap();
}

/// A sandbox with no proxy mapped, has no way out, and nothing listens where a proxy would
/// be.
async fn a_sandbox_with_no_proxy_has_no_way_out(backend: &dyn Backend) {
    let (proxy, _) = server("proxied").await;
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("no-proxy", base.path(), &work))
        .await
        .unwrap();
    let script = format!(
        "env | grep -i _proxy; curl -s -m 5 http://example.invalid/ || echo no-route; curl -s -m 5 -x http://{proxy} http://example.invalid/ || echo no-proxy"
    );
    let out = run(&sandbox, &script).await;
    assert_eq!(stdout(&out), "no-route\nno-proxy", "{}", text(&out));
    sandbox.destroy().await.unwrap();
}

/// What a sandbox shows of a login: one file of it, bound read-write into a directory of the
/// agent's own. Rewritten in place, it reaches the builder's file, as Claude Code writes it once
/// its rename over the file fails with `EBUSY`; a rename over it fails and leaves the builder's
/// file as it was, as Codex's refresh does; nothing else of the login is inside; and a lock taken
/// beside the agent's directory lands in the directory every sandbox on the login shares.
async fn login_link_is_writable(backend: &dyn Backend) {
    let base = scratch();
    let claude = dir(base.path().join("claude-login"));
    std::fs::write(claude.join(".credentials.json"), "old").unwrap();
    std::fs::write(claude.join("history.jsonl"), "builder-history").unwrap();
    let shared = dir(base.path().join("logins/claude"));
    let inside = dir(shared.join("login"));
    let own = dir(base.path().join("own"));
    std::fs::write(own.join(".credentials.json"), "").unwrap();
    let work = dir(base.path().join("work"));
    let mut spec = spec("login", base.path(), &work);
    spec.paths = vec![
        Mount::read_write(&shared),
        Mount::bound(&own, &inside, Access::ReadWrite),
        Mount::bound(
            claude.join(".credentials.json"),
            inside.join(".credentials.json"),
            Access::ReadWrite,
        ),
    ];
    let sandbox = backend.create(spec).await.unwrap();
    let script = format!(
        "l={inside}; cat $l/.credentials.json; echo; \\
         echo new > $l/.credentials.json.tmp && mv $l/.credentials.json.tmp $l/.credentials.json \\
           2>/dev/null && echo renamed-over-the-mount; \\
         printf claude > $l/.credentials.json && echo wrote-in-place; \\
         echo session > $l/session.jsonl; mkdir $l.lock && echo locked-beside; \\
         ls {claude} 2>/dev/null && echo the-login-dir-is-there; echo done",
        inside = inside.display(),
        claude = claude.display(),
    );
    let out = run(&sandbox, &script).await;
    assert_eq!(
        stdout(&out),
        "old\nwrote-in-place\nlocked-beside\ndone",
        "{}",
        text(&out)
    );
    assert_eq!(
        std::fs::read_to_string(claude.join(".credentials.json")).unwrap(),
        "claude"
    );
    assert_eq!(
        std::fs::read_to_string(own.join("session.jsonl")).unwrap(),
        "session\n",
        "what the program writes beside its login is the agent's"
    );
    assert!(shared.join("login.lock").is_dir());
    sandbox.destroy().await.unwrap();
}

/// Why a driver's login can go stale: a file bound into a sandbox is the file its path named
/// when the command started, for the command's life. The builder's own Claude Code refreshes its
/// login by renaming a new file over the old one, so a driver already running still reads the
/// old file, whose refresh token that refresh spent, while the next command reads the new one.
/// Only on bubblewrap, the backend the daemon runs on Linux: how a container's file binds follow
/// a rename was not checked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_file_renamed_over_outside_reaches_only_the_commands_started_after() {
    if unusable("bubblewrap", bubblewrap_works()) {
        return;
    }
    let backend = bubblewrap();
    let base = scratch();
    let claude = dir(base.path().join("claude-login"));
    let login = claude.join(".credentials.json");
    std::fs::write(&login, "old").unwrap();
    let shared = dir(base.path().join("logins/claude"));
    let inside = dir(shared.join("login"));
    let own = dir(base.path().join("own"));
    std::fs::write(own.join(".credentials.json"), "").unwrap();
    let work = dir(base.path().join("work"));
    let mut spec = spec("stale-login", base.path(), &work);
    spec.paths = vec![
        Mount::read_write(&shared),
        Mount::bound(&own, &inside, Access::ReadWrite),
        Mount::bound(&login, inside.join(".credentials.json"), Access::ReadWrite),
    ];
    let sandbox = backend.create(spec).await.unwrap();
    let file = inside.join(".credentials.json");
    let running = spawn(
        &sandbox,
        &format!(
            "cat {f}; echo; touch started; while [ ! -e refreshed ]; do sleep 0.05; done; \
             cat {f}; echo",
            f = file.display()
        ),
        &base_env(&sandbox),
    );
    let started = work.join("started");
    tokio::time::timeout(Duration::from_secs(30), async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the running command read the login");
    // The builder's program refreshes: a new file renamed over the old.
    let fresh = claude.join(".credentials.json.tmp");
    std::fs::write(&fresh, "new").unwrap();
    std::fs::rename(&fresh, &login).unwrap();
    std::fs::write(work.join("refreshed"), "").unwrap();
    let out = tokio::time::timeout(Duration::from_secs(30), running.wait_with_output())
        .await
        .expect("the running command ends")
        .unwrap();
    assert_eq!(stdout(&out), "old\nold", "{}", text(&out));
    let next = run(&sandbox, &format!("cat {}", file.display())).await;
    assert_eq!(stdout(&next), "new", "{}", text(&next));
    sandbox.destroy().await.unwrap();
}

/// The real `claude` and `codex` start inside far enough to print their versions. No login is
/// visible: the home is the sandbox's own.
async fn real_harnesses_start(backend: &dyn Backend) {
    let (Some(claude), Some(codex)) = (program_paths("claude"), program_paths("codex")) else {
        return;
    };
    let base = scratch();
    let work = dir(base.path().join("work"));
    let mut spec = spec("harnesses", base.path(), &work);
    let path = format!(
        "{}:{}/bin:/usr/bin:/bin",
        claude[0].parent().unwrap().display(),
        codex[0].display()
    );
    spec.programs = claude.into_iter().chain(codex).collect();
    let sandbox = backend.create(spec).await.unwrap();
    let mut env = base_env(&sandbox);
    env[0].1 = path;
    env.push(("DISABLE_AUTOUPDATER".into(), "1".into()));
    let out = run_env(&sandbox, "claude --version && codex --version", &env).await;
    let said = stdout(&out);
    assert!(
        said.contains("(Claude Code)") && said.contains("codex"),
        "{}",
        text(&out)
    );
    eprintln!("inside: {said}");
    sandbox.destroy().await.unwrap();
}

/// A driver started in a pseudo-terminal, as a terminal driver is, has a terminal inside. The
/// host's `script` stands in for the drivers crate's terminal.
async fn terminal_reaches_inside(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("tty", base.path(), &work))
        .await
        .unwrap();
    let line = sandbox
        .wrap()
        .apply(sh("test -t 0 && test -t 1 && echo has-a-terminal"));
    let quoted: Vec<String> = std::iter::once(line.program.into_os_string())
        .chain(line.args)
        .map(|a| format!("'{}'", a.to_string_lossy().replace('\'', "'\\''")))
        .collect();
    let out = tokio::process::Command::new("script")
        .args(["-qec", &quoted.join(" "), "/dev/null"])
        .env_clear()
        .envs(base_env(&sandbox))
        .current_dir(&work)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .unwrap();
    assert!(stdout(&out).contains("has-a-terminal"), "{}", text(&out));
    sandbox.destroy().await.unwrap();
}

/// A Unix socket made inside, in a mapped directory, takes connections from the host, as Codex's
/// app-server's does from the daemon.
async fn host_reaches_a_socket_inside(backend: &dyn Backend) {
    let Some(node) = program_paths("node") else {
        panic!("node is not installed on this machine");
    };
    let base = scratch();
    let work = dir(base.path().join("work"));
    let mut spec = spec("socket", base.path(), &work);
    let node_bin = node[0].join("bin");
    spec.programs = node;
    let sandbox = backend.create(spec).await.unwrap();
    let mut env = base_env(&sandbox);
    env[0].1 = format!("{}:/usr/bin:/bin", node_bin.display());
    let socket = work.join("app.sock");
    let serve = format!(
        "exec node -e \"require('net').createServer(s=>s.end('from inside')).listen('{}')\"",
        socket.display()
    );
    sandbox.start_process(sh(&serve), env, None).await.unwrap();
    let mut said = String::new();
    for _ in 0..100 {
        if let Ok(mut s) = tokio::net::UnixStream::connect(&socket).await {
            s.read_to_string(&mut said).await.unwrap();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(said, "from inside");
    sandbox.destroy().await.unwrap();
}

/// A program and a directory that live under the host's `/tmp` are mounted into the sandbox's own
/// `/tmp`, and once the sandbox is gone the builder can remove everything it kept.
async fn a_path_under_tmp_leaves_nothing_behind(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let host_tmp = tempfile::tempdir_in("/tmp").unwrap();
    let tools = dir(host_tmp.path().join("deep/tools"));
    std::fs::write(tools.join("listed"), "in a directory").unwrap();
    let program = dir(host_tmp.path().join("deep/bin")).join("program");
    std::fs::write(&program, "a program").unwrap();
    let mut spec = spec("tmp", base.path(), &work);
    spec.programs = vec![program.clone()];
    spec.paths = vec![Mount::read_only(&tools)];
    let sandbox = backend.create(spec).await.unwrap();
    let script = format!("cat {} {}/listed", program.display(), tools.display());
    let out = run(&sandbox, &script).await;
    assert_eq!(stdout(&out), "a programin a directory", "{}", text(&out));
    sandbox.destroy().await.unwrap();
    let kept = base.path().to_owned();
    base.close()
        .unwrap_or_else(|e| panic!("{} is left behind: {e}", kept.display()));
}

/// A port a process serves inside, when its start asks for it, answers on a free port of the
/// host's loopback and on no other address. Two sandboxes serving the same port inside get
/// different ports on the host. The listener closes when the process is stopped, when it exits
/// by itself, and when its sandbox is destroyed.
async fn a_served_port_is_reachable_on_the_hosts_loopback_only(backend: &dyn Backend) {
    let base = scratch();
    let (a, a_env) = node_sandbox(backend, base.path(), "expose-a").await;
    let (b, b_env) = node_sandbox(backend, base.path(), "expose-b").await;
    let first = a
        .start_process(sh(&serve_on_18080("from a")), a_env.clone(), Some(18080))
        .await
        .unwrap();
    let second = b
        .start_process(sh(&serve_on_18080("from b")), b_env, Some(18080))
        .await
        .unwrap();
    let (at_a, at_b) = (first.exposed.unwrap(), second.exposed.unwrap());
    assert_eq!(fetch(at_a, "/").await, "from a");
    assert_eq!(fetch(at_b, "/").await, "from b");
    assert_ne!(at_a.port(), at_b.port());

    for at in [at_a, at_b] {
        assert_eq!(at.ip(), IpAddr::from(Ipv4Addr::LOCALHOST));
        #[cfg(target_os = "linux")]
        assert_eq!(
            listening_on(at.port()),
            ["127.0.0.1"],
            "the only socket listening on {} is on the loopback",
            at.port()
        );
        let udp = UdpSocket::bind("0.0.0.0:0").unwrap();
        udp.connect("1.1.1.1:80").unwrap();
        let host_ip = udp.local_addr().unwrap().ip();
        assert!(
            tokio::net::TcpStream::connect((host_ip, at.port()))
                .await
                .is_err(),
            "{host_ip}:{} answered",
            at.port()
        );
    }
    let listed = a.processes();
    assert_eq!(listed[0].exposed, Some(at_a));

    // Stopped.
    a.stop_process(first.id).await.unwrap();
    closed(at_a).await;
    // Exited by itself: the server ends after answering `/quit`.
    assert_eq!(fetch(at_b, "/quit").await, "from b");
    assert_eq!(second.exit.wait().await, Some(3));
    closed(at_b).await;
    let listed = b.processes();
    assert!(
        !listed[0].running && listed[0].exposed.is_none(),
        "{listed:?}"
    );
    // With its sandbox.
    let third = a
        .start_process(sh(&serve_on_18080("again")), a_env, Some(18080))
        .await
        .unwrap();
    let at = third.exposed.unwrap();
    // The first server was stopped above, so nothing but the third can answer on a's 18080.
    assert_eq!(
        fetch(at, "/").await,
        "again",
        "a server stopped in sandbox a still answers there"
    );
    a.destroy().await.unwrap();
    closed(at).await;
    b.destroy().await.unwrap();
}

async fn node_sandbox(
    backend: &dyn Backend,
    base: &std::path::Path,
    test: &str,
) -> (x100_sandbox::Sandbox, Vec<(String, String)>) {
    let Some(node) = program_paths("node") else {
        panic!("node is not installed on this machine");
    };
    let node_bin = node[0].join("bin");
    let work = dir(base.join(test));
    let mut spec = spec(test, base, &work);
    spec.programs = node;
    let sandbox = backend.create(spec).await.unwrap();
    let mut env = base_env(&sandbox);
    env[0].1 = format!("{}:/usr/bin:/bin", node_bin.display());
    (sandbox, env)
}

/// A server on the sandbox's port 18080 that answers `body`, and exits with code 3 once it has
/// answered `/quit`.
fn serve_on_18080(body: &str) -> String {
    format!(
        "exec node -e \"require('http').createServer((q,s)=>s.end('{body}',q.url==='/quit'?()=>process.exit(3):undefined)).listen(18080,'127.0.0.1')\""
    )
}

/// The body of `path` at `at`, once the server behind it answers.
async fn fetch(at: SocketAddr, path: &str) -> String {
    for _ in 0..100 {
        if let Some(body) = get(at, path).await {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("nothing answered at {at}{path}");
}

async fn get(at: SocketAddr, path: &str) -> Option<String> {
    let mut s = tokio::net::TcpStream::connect(at).await.ok()?;
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: x\r\n\r\n").as_bytes())
        .await
        .ok()?;
    let mut answer = String::new();
    s.read_to_string(&mut answer).await.ok()?;
    answer
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
}

/// Waits until nothing takes connections at `at`.
async fn closed(at: SocketAddr) {
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(at).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{at} still takes connections");
}

/// The local addresses of every socket in the host's network that listens on `port`.
#[cfg(target_os = "linux")]
fn listening_on(port: u16) -> Vec<String> {
    const LISTEN: &str = "0A";
    let mut found = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let text = std::fs::read_to_string(table).unwrap_or_default();
        for line in text.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (Some(local), Some(state)) = (fields.get(1), fields.get(3)) else {
                continue;
            };
            let Some((ip, p)) = local.split_once(':') else {
                continue;
            };
            if *state != LISTEN || u16::from_str_radix(p, 16) != Ok(port) {
                continue;
            }
            // The table prints an IPv4 address as the word its bytes make in the host's order;
            // anything on IPv6 is kept as written, which no expected address equals.
            found.push(match u32::from_str_radix(ip, 16) {
                Ok(word) if ip.len() == 8 => Ipv4Addr::from(word.to_ne_bytes()).to_string(),
                _ => ip.to_owned(),
            });
        }
    }
    found
}

/// A `config.worktree` an agent made a link, under an earlier build or with no sandbox, is
/// replaced by an empty file of its own before it is bound, so the bind shows nothing it names,
/// and the file it named is left as it was. A worktree's `.git` that is a link is refused.
#[test]
fn links_in_the_worktrees_git_files_are_replaced_or_refused() {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let agent = AgentId::from_u128(1);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = private(&git, &wt, &branch);
    let admin = project
        .join(".git/worktrees")
        .join(x100_store::short_id(agent));
    let builders = base.path().join("builders-config");
    std::fs::write(&builders, "[core]\n\tfsmonitor = /bin/true\n").unwrap();
    let config = admin.join("config.worktree");
    let _ = std::fs::remove_file(&config);
    std::os::unix::fs::symlink(&builders, &config).unwrap();
    let mounts = git_paths(&wt, &p, &base.path().join("sandbox")).unwrap();
    let md = std::fs::symlink_metadata(&config).unwrap();
    assert!(md.file_type().is_file() && md.len() == 0, "{md:?}");
    assert_eq!(
        std::fs::read_to_string(&builders).unwrap(),
        "[core]\n\tfsmonitor = /bin/true\n"
    );
    assert!(mounts.contains(&Mount::read_only(&config)));
    // Nothing of the repository's own git directory is bound but its objects, read-only.
    let real = project.join(".git");
    for m in &mounts {
        if m.path.starts_with(&real)
            && m.path != real.join("worktrees").join(x100_store::short_id(agent))
        {
            assert!(m.path.starts_with(&admin), "{m:?}");
        }
    }
    // A `.git` that is a link is not made a sandbox over.
    let marker = wt.join(".git");
    let text = std::fs::read_to_string(&marker).unwrap();
    let elsewhere = base.path().join("elsewhere.git");
    std::fs::write(&elsewhere, &text).unwrap();
    std::fs::remove_file(&marker).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &marker).unwrap();
    let refused = git_paths(&wt, &p, &base.path().join("sandbox"))
        .unwrap_err()
        .to_string();
    assert!(refused.contains("not a file of its own"), "{refused}");
}
