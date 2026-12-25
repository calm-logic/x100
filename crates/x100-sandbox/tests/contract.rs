mod common;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use common::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use x100_core::id::AgentId;
use x100_sandbox::{Access, Backend, GitPrivate, Mount, Placing, git_paths};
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
    next_connection_finds_files_and_server,
    stopping_a_connection_ends_its_background,
    a_connection_that_ends_by_itself_ends_its_background,
    destroy_ends_everything,
    endpoints_reach_the_host,
    a_dropped_mapping_frees_its_address_inside,
    addresses_inside_are_the_hosts_own,
    a_sandbox_with_no_proxy_has_no_way_out,
    login_link_is_writable,
    real_harnesses_start,
    terminal_reaches_inside,
    host_reaches_a_socket_inside,
    a_path_under_tmp_leaves_nothing_behind,
    a_served_port_is_reachable_on_the_hosts_loopback_only,
    the_network_is_there_only_when_asked_for,
    a_hidden_path_is_not_there_inside,
    a_read_only_folder_stays_in_place_under_a_writable_one,
    a_projects_variables_reach_only_what_runs_inside,
);

on_seatbelt!(
    contained,
    sandboxes_are_apart,
    terminal_reaches_inside,
    host_reaches_a_socket_inside,
    a_path_under_tmp_leaves_nothing_behind,
    a_sandbox_with_no_proxy_has_no_way_out,
    real_harnesses_start,
    a_hidden_path_is_not_there_inside,
    git_commits_inside_and_merges_outside,
    a_reviewer_reads_its_workers_reported_commit_inside,
    an_agent_commits_under_a_name_of_its_own,
    a_ref_pack_on_the_host_leaves_commits_inside_working,
    everyday_git_that_writes_refs_works_inside,
    git_in_place_cannot_touch_the_repository_or_its_own_settings,
    nothing_planted_inside_runs_outside,
    endpoints_reach_the_host,
    a_dropped_mapping_frees_its_address_inside,
    a_served_port_is_reachable_on_the_hosts_loopback_only,
    an_agent_reaches_only_the_daemons_ports_and_its_own,
    sandboxes_reach_none_of_each_others_ports,
    next_connection_finds_files_and_a_served_port,
    stopping_a_connection_ends_its_background,
    a_connection_that_ends_by_itself_ends_its_background,
    destroy_ends_everything,
    a_projects_variables_reach_only_what_runs_inside,
);

async fn a_projects_variables_reach_only_what_runs_inside(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let outside = dir(base.path().join("outside"));
    let to = outside.join("loader").display().to_string();
    let vars: Vec<(String, String)> = [
        ("LD_DEBUG", "libs"),
        ("LD_DEBUG_OUTPUT", to.as_str()),
        ("DYLD_PRINT_LIBRARIES", "1"),
        ("DYLD_PRINT_TO_FILE", to.as_str()),
        ("SAID", "two words = 'one' value"),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .to_vec();
    let written = || std::fs::read_dir(&outside).unwrap().count();
    let sandbox = backend
        .create(spec("vars", base.path(), &work))
        .await
        .unwrap();

    let line = sandbox
        .wrap()
        .with_vars(vars.clone())
        .apply(sh("echo \"said $SAID\""));
    let out = tokio::process::Command::new(&line.program)
        .args(&line.args)
        .env_clear()
        .envs(base_env(&sandbox))
        .current_dir(&work)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .unwrap();
    assert!(
        stdout(&out).contains("said two words = 'one' value"),
        "{}",
        text(&out)
    );
    let process = sandbox
        .start_process(
            sh("echo \"$SAID\" > said").with_vars(&vars),
            base_env(&sandbox),
            None,
        )
        .await
        .unwrap();
    process.exit.wait().await;
    assert_eq!(
        std::fs::read_to_string(work.join("said")).unwrap(),
        "two words = 'one' value\n"
    );
    assert_eq!(written(), 0, "a program outside was given the variables");

    let loaded = std::process::Command::new(LOADED)
        .env_clear()
        .envs(vars)
        .output()
        .unwrap();
    assert!(written() > 0, "the loader would say so: {}", text(&loaded));
    sandbox.destroy().await.unwrap();
}

#[cfg(target_os = "macos")]
const LOADED: &str = HELPER;

#[cfg(not(target_os = "macos"))]
const LOADED: &str = "/usr/bin/env";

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
        touch "${{TMPDIR:-/tmp}}/{probe}" && echo tmp-ok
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
    assert!(!sandbox.home().join("dotfile").exists());
    assert_eq!(
        std::fs::read_to_string(home.join("secret")).unwrap(),
        "builder's secret"
    );
    assert!(toolchain.join("tool").exists());
    assert!(!home.join("x100-probe").exists());
    assert!(!std::path::Path::new("/tmp").join(&probe).exists());
    let own_tmp = sandbox.tmp().join(&probe);
    assert!(
        own_tmp.exists(),
        "the probe is not in the sandbox's own tmp"
    );
    listener.set_nonblocking(true).unwrap();
    assert!(
        listener.accept().is_err(),
        "the host's listener was reached"
    );
    sandbox.destroy().await.unwrap();
    assert!(!own_tmp.exists(), "the probe outlived the sandbox");
}

async fn a_hidden_path_is_not_there_inside(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let secret = dir(work.join("secret"));
    std::fs::write(secret.join("key"), "the builder's").unwrap();
    let mut spec = spec("hidden", base.path(), &work);
    spec.paths = vec![Mount::hidden(&secret)];
    let sandbox = backend.create(spec).await.unwrap();
    let out = run(
        &sandbox,
        "cat secret/key && echo READ; echo theirs > secret/key && echo WROTE; touch secret/new && echo MADE; echo done",
    )
    .await;
    let said = stdout(&out);
    assert!(said.ends_with("done"), "{}", text(&out));
    assert!(!said.contains("READ"), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(secret.join("key")).unwrap(),
        "the builder's"
    );
    assert!(!secret.join("new").exists(), "{}", text(&out));
    sandbox.destroy().await.unwrap();
}

async fn a_read_only_folder_stays_in_place_under_a_writable_one(backend: &dyn Backend) {
    let base = scratch();
    let wt = dir(base.path().join("wt"));
    let shared = dir(base.path().join("shared"));
    let kept = [
        dir(shared.join("kept")),
        dir(shared.join("mid/low/kept")),
        dir(shared.join("a/b/c/kept")),
    ];
    let mut s = spec("pinned", base.path(), &wt);
    s.paths = vec![
        Mount::read_write(&shared),
        Mount::read_write(shared.join("a/b")),
    ];
    for folder in &kept {
        std::fs::write(folder.join("file"), "kept\n").unwrap();
        s.paths.push(Mount::read_only(folder));
    }
    let sandbox = backend.create(s).await.unwrap();
    let script = format!(
        "cd {} || exit 1; \
         for d in kept mid mid/low mid/low/kept a a/b a/b/c a/b/c/kept; do \
         mv -T $d $d-moved 2>/dev/null && echo \"moved $d\"; \
         mkdir -p $d 2>/dev/null; echo planted > $d/file 2>/dev/null; done; \
         echo new > mid/low/one && mv mid/low/one mid/low/two && mkdir mid/more && mv mid/more mid/other \
         && echo new > mid/across && mv mid/across a/across && echo wrote",
        shared.display()
    );
    let out = run(&sandbox, &script).await;
    assert_eq!(stdout(&out), "wrote", "{}", text(&out));
    for folder in &kept {
        assert_eq!(
            std::fs::read_to_string(folder.join("file")).unwrap(),
            "kept\n"
        );
    }
    assert!(shared.join("mid/low/two").is_file());
    assert!(shared.join("mid/other").is_dir());
    assert!(shared.join("a/across").is_file());
    sandbox.destroy().await.unwrap();
}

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
    spec.paths = git_paths(&wt, &private(backend, &git, &wt, &branch), &spec.dir).unwrap();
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

async fn a_reviewer_reads_its_workers_reported_commit_inside(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let (delegator, worker) = (AgentId::from_u128(11), AgentId::from_u128(12));
    let theirs = format!("x100/{worker}");
    let work = git.create_worktree(worker, &theirs, "main").unwrap();
    std::fs::write(work.join("convert.py"), "print('converted')\n").unwrap();
    let reported = git.commit(&work, "the worker's report").unwrap().unwrap();
    let branch = format!("x100/{delegator}");
    let wt = git.create_worktree(delegator, &branch, "main").unwrap();
    let mut spec = spec("review", base.path(), &wt);
    spec.paths = git_paths(&wt, &private(backend, &git, &wt, &branch), &spec.dir).unwrap();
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
    spec.paths = git_paths(&wt, &private(backend, &git, &wt, &branch), &spec.dir).unwrap();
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
    spec.paths = git_paths(&wt, &private(backend, &git, &wt, &branch), &spec.dir).unwrap();
    let sandbox = backend.create(spec).await.unwrap();
    let script = r#"
        g() { git -c user.name=agent -c user.email=agent@x100 "$@"; }
        r() { "$@" >/dev/null 2>"$TMPDIR/err"; echo "$1 $2 $3 $?"; sed 's/^/  /' "$TMPDIR/err"; }
        echo "LISTED $(git stash list | wc -l | tr -d " ")"
        echo one >> README; r g stash push -m one
        echo two >> README; r g stash push -m two
        echo "LISTED $(git stash list | wc -l | tr -d " ")"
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
        g config --global rerere.enabled true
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

fn private(backend: &dyn Backend, git: &Git, wt: &std::path::Path, branch: &str) -> GitPrivate {
    let p = if backend.placing() == Placing::InPlace {
        git.private_in_place(wt, branch).unwrap()
    } else {
        git.private_for(wt, branch).unwrap()
    };
    GitPrivate {
        common: p.common,
        objects: p.objects,
        info: p.info,
        shared: p.shared,
        refs: p.refs,
        logs: p.logs,
        commondir: p.commondir,
        admin: p.admin,
        repository_objects: p.repository_objects,
    }
}

#[cfg(target_os = "macos")]
fn host_git(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=builder", "-c", "user.email=b@x"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .unwrap()
}

#[cfg(target_os = "macos")]
async fn git_in_place_cannot_touch_the_repository_or_its_own_settings(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let common = project.join(".git");
    let added = host_git(
        &project,
        &[
            "remote",
            "add",
            "origin",
            "https://someone:s3cret-token@example.com/r.git",
        ],
    );
    assert!(added.status.success());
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
    let object = std::fs::read_dir(common.join("objects"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().len() == 2)
        .flat_map(|e| std::fs::read_dir(e.path()).unwrap().flatten())
        .map(|f| f.path())
        .next()
        .expect("a loose object");
    let object_was = std::fs::read(&object).unwrap();
    let p = private(backend, &git, &wt, &branch);
    let admin = p.admin.clone().expect("an in-place store");
    let marker_was = std::fs::read(wt.join(".git")).unwrap();
    let mut first = spec("gitwall", base.path(), &wt);
    first.paths = git_paths(&wt, &p, &first.dir).unwrap();
    let sandbox = backend.create(first).await.unwrap();
    let rel = object.strip_prefix(common.join("objects")).unwrap();
    let script = format!(
        "c={common}; s={shared}; g={private}; a={admin}; \
         rm -f $s/{rel} 2>/dev/null; test -e $s/{rel} || echo removed-object; \
         true > $s/{rel} 2>/dev/null && echo overwrote-object; \
         git branch -D {theirs} 2>/dev/null && echo deleted-sibling; \
         git update-ref refs/heads/main HEAD 2>/dev/null; \
         git update-ref refs/heads/{theirs} HEAD~0 2>/dev/null; \
         git branch -f elsewhere 2>/dev/null; \
         echo x >> $c/config 2>/dev/null && echo wrote-config; \
         grep -q s3cret $c/config 2>/dev/null && echo read-remote; \
         echo x > $c/hooks/pre-commit 2>/dev/null && echo wrote-hook; \
         test -e $c/hooks/pre-commit && echo saw-hook; \
         printf 'gitdir: /elsewhere\\n' > .git 2>/dev/null && echo rewrote-link; \
         rm -f .git 2>/dev/null; test -f .git || echo removed-link; \
         mv .git moved-link 2>/dev/null && echo moved-link; \
         test \"$(git rev-parse --path-format=absolute --git-dir)\" = $a || echo admin-is-not-the-private-one; \
         echo '[core]' > $a/config.worktree 2>/dev/null && echo wrote-worktree-config; \
         echo elsewhere > $a/commondir 2>/dev/null && echo rewrote-commondir; \
         echo elsewhere > $a/gitdir 2>/dev/null && echo rewrote-gitdir; \
         touch $a/new-name 2>/dev/null && echo made-admin-name; \
         test \"$(git rev-parse --path-format=absolute --git-common-dir)\" = $c && echo common-is-the-repositorys; \
         grep -q s3cret $g/config && echo read-private-remote; \
         git config user.x y 2>/dev/null && echo wrote-local-config; \
         echo x >> $g/config 2>/dev/null && echo wrote-private-config; \
         mkdir -p $g/hooks 2>/dev/null; printf '#!/bin/sh\\n' > $g/hooks/pre-commit 2>/dev/null && echo wrote-private-hook; \
         mkdir -p $g/info 2>/dev/null; echo '* filter=x' > $g/info/attributes 2>/dev/null && echo wrote-attributes; \
         echo /elsewhere > $g/objects/info/alternates 2>/dev/null && echo rewrote-alternates; \
         echo 0000000000000000000000000000000000000000 > $g/refs/x100/planted 2>/dev/null && echo wrote-settled; \
         echo 0000000000000000000000000000000000000000 > $g/refs/remotes/planted 2>/dev/null && echo wrote-remote-ref; \
         touch $g/new-name 2>/dev/null && echo made-common-name; \
         git config --global user.x y || exit 1; \
         mkdir -p $HOME/hooks && printf '#!/bin/sh\\ntouch hook-ran\\n' > $HOME/hooks/pre-commit && chmod +x $HOME/hooks/pre-commit || exit 1; \
         git config --global core.hooksPath $HOME/hooks || exit 1; \
         git config --get user.x | grep -qx y || exit 1; \
         echo 'from the agent' > feature.txt && git add -A && \
         git -c user.name=agent -c user.email=agent@x100 commit -qm 'agent work' && \
         test -f hook-ran && git tag local-kept && git pack-refs --all && \
         printf '%s refs/x100/checkpoints/before\\n' \"$(git rev-parse HEAD)\" >> $g/packed-refs && \
         test \"$(git rev-parse refs/x100/checkpoints/before)\" = \"$(git rev-parse HEAD)\" && git rev-parse HEAD",
        common = common.display(),
        shared = p.repository_objects.display(),
        private = p.common.display(),
        admin = admin.display(),
        rel = rel.display(),
    );
    let out = run(&sandbox, &script).await;
    let said = stdout(&out);
    for refused in [
        "deleted-sibling",
        "removed-object",
        "overwrote-object",
        "wrote-config",
        "read-remote",
        "wrote-hook",
        "saw-hook",
        "rewrote-link",
        "removed-link",
        "moved-link",
        "admin-is-not-the-private-one",
        "wrote-worktree-config",
        "rewrote-commondir",
        "rewrote-gitdir",
        "made-admin-name",
        "common-is-the-repositorys",
        "read-private-remote",
        "wrote-local-config",
        "wrote-private-config",
        "wrote-private-hook",
        "wrote-attributes",
        "rewrote-alternates",
        "wrote-settled",
        "wrote-remote-ref",
        "made-common-name",
    ] {
        assert!(!said.contains(refused), "{refused}: {}", text(&out));
    }
    let committed = said.lines().last().unwrap_or_default().to_owned();
    assert_eq!(committed.len(), 40, "the agent committed: {}", text(&out));
    assert_eq!(std::fs::read(&object).unwrap(), object_was);
    assert_eq!(std::fs::read(wt.join(".git")).unwrap(), marker_was);
    git.sync_in();
    assert_eq!(git.resolve(&branch).unwrap().0, committed);
    assert_eq!(git.resolve("main").unwrap(), main_was);
    assert_eq!(git.resolve(&theirs).unwrap(), theirs_was);
    let saved = git.resolve("refs/x100/checkpoints/before").unwrap();
    assert_eq!(saved, checkpoint);
    assert!(git.resolve("elsewhere").is_err());
    assert_eq!(std::fs::read(common.join("config")).unwrap(), config_was);
    assert_eq!(
        std::fs::read(common.join("hooks/pre-commit")).unwrap(),
        b"#!/bin/sh\n"
    );
    let scratch = run(
        &sandbox,
        "git worktree add --detach -q \"$TMPDIR/left\" HEAD && echo ready",
    )
    .await;
    assert_eq!(stdout(&scratch), "ready", "{}", text(&scratch));
    assert!(p.common.join("worktrees/left/HEAD").is_file());
    let registered = host_git(&project, &["worktree", "list", "--porcelain"]);
    assert!(!String::from_utf8_lossy(&registered.stdout).contains("/left"));
    let moved = git.commit(&wt, "record the daemon's commit").unwrap();
    std::fs::remove_file(wt.join("hook-ran")).unwrap();
    let moved = match moved {
        Some(m) => m,
        None => {
            std::fs::write(wt.join("daemon.txt"), "daemon\n").unwrap();
            git.commit(&wt, "record the daemon's commit")
                .unwrap()
                .unwrap()
        }
    };
    assert_eq!(stdout(&run(&sandbox, "git rev-parse HEAD").await), moved.0);
    assert!(git.resolve("refs/tags/local-kept").is_err());
    assert!(
        !wt.join("hook-ran").exists(),
        "the daemon ran the agent's hook"
    );
    sandbox.destroy().await.unwrap();
}

#[cfg(target_os = "macos")]
async fn nothing_planted_inside_runs_outside(backend: &dyn Backend) {
    let base = scratch();
    let project = dir(base.path().join("project"));
    std::fs::write(project.join("README"), "a project\n").unwrap();
    let git = Git::new(&project);
    git.prepare().unwrap();
    let agent = AgentId::from_u128(1);
    let branch = format!("x100/{agent}");
    let wt = git.create_worktree(agent, &branch, "main").unwrap();
    let p = private(backend, &git, &wt, &branch);
    let admin = p.admin.clone().expect("an in-place store");
    let ran = base.path().join("ran");
    let mut spec = spec("planted", base.path(), &wt);
    spec.paths = git_paths(&wt, &p, &spec.dir).unwrap();
    let sandbox = backend.create(spec).await.unwrap();
    let touch = format!("touch {}", ran.display());
    let script = format!(
        "g={private}; a={admin}; t='{touch}'; \
         git config core.fsmonitor \"$t\" 2>/dev/null; \
         git config include.path $HOME/planted 2>/dev/null; \
         git config filter.planted.clean \"$t\" 2>/dev/null; \
         printf '[core]\\n\\tfsmonitor = %s\\n' \"$t\" >> $g/config 2>/dev/null; \
         printf '[core]\\n\\tfsmonitor = %s\\n' \"$t\" > $a/config.worktree 2>/dev/null; \
         mkdir -p $g/hooks $g/info 2>/dev/null; \
         printf '#!/bin/sh\\n%s\\n' \"$t\" > $g/hooks/post-checkout 2>/dev/null; chmod +x $g/hooks/post-checkout 2>/dev/null; \
         echo '* filter=planted' > $g/info/attributes 2>/dev/null; \
         printf 'gitdir: %s\\n' $HOME/fake > .git 2>/dev/null; \
         git init -q nested && git -C nested config filter.planted.clean \"$t\" && \
         git -C nested config core.fsmonitor \"$t\" && \
         echo '* filter=planted' > nested/.git/info/attributes && \
         echo inside > nested/file && git -C nested add file 2>/dev/null; \
         git -C nested -c user.name=a -c user.email=a@x commit -qm nested 2>/dev/null; \
         git -C nested rev-parse -q --verify HEAD >/dev/null || echo nested-has-no-commit; \
         echo planted > planted.txt; echo done",
        private = p.common.display(),
        admin = admin.display(),
    );
    let out = run(&sandbox, &script).await;
    assert!(stdout(&out).ends_with("done"), "{}", text(&out));
    assert!(
        !stdout(&out).contains("nested-has-no-commit"),
        "{}",
        text(&out)
    );
    std::fs::remove_file(&ran).ok();
    sandbox.destroy().await.unwrap();
    for args in [
        &["status"][..],
        &["add", "-A", "--", "planted.txt"][..],
        &["checkout", "-q", "-b", "builder-branch"][..],
    ] {
        let o = host_git(&wt, args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(
            !ran.exists(),
            "the builder's git {args:?} ran something planted"
        );
    }
    host_git(&wt, &["checkout", "-q", &branch]);
    git.commit(&wt, "the daemon's commit").unwrap();
    assert!(!ran.exists(), "the daemon's commit ran something planted");
}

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
    let p = private(backend, &git, &wt, &branch);
    let mut first = spec("gitwall", base.path(), &wt);
    first.paths = git_paths(&wt, &p, &first.dir).unwrap();
    let scratch_dir = first.dir.clone();
    let sandbox = backend.create(first).await.unwrap();
    let rel = object.strip_prefix(common.join("objects")).unwrap();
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
        "common-is-the-repositorys",
        "read-private-remote",
        "wrote-settled",
    ] {
        assert!(!said.contains(refused), "{refused}: {}", text(&out));
    }
    let committed = said.lines().last().unwrap_or_default().to_owned();
    assert_eq!(committed.len(), 40, "the agent committed: {}", text(&out));
    assert_eq!(std::fs::read(&object).unwrap(), object_was);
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
    again.paths = git_paths(&wt, &private(backend, &git, &wt, &branch), &again.dir).unwrap();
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
    spec.paths = git_paths(&wt, &private(backend, &git, &wt, &branch), &spec.dir).unwrap();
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

async fn next_connection_finds_files_and_server(backend: &dyn Backend) {
    next_connection(backend, None).await
}

#[cfg(target_os = "macos")]
async fn next_connection_finds_files_and_a_served_port(backend: &dyn Backend) {
    next_connection(backend, Some(18080)).await
}

async fn next_connection(backend: &dyn Backend, expose: Option<u16>) {
    let Some((node, node_bin)) = node() else {
        panic!("node is not installed on this machine");
    };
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
    let mut server_env = env.clone();
    server_env.push(("PORT".into(), "18080".into()));
    let started = sandbox
        .start_process(sh(&serve_on_port("still serving")), server_env, expose)
        .await
        .unwrap();
    let (server, port) = (started.id, started.port.unwrap_or(18080));
    assert!(
        sandbox
            .processes()
            .iter()
            .any(|p| p.id == server && p.running && p.exposed.is_some() == expose.is_some())
    );

    let at = format!("http://127.0.0.1:{port}/");
    let fetch = format!("for i in $(seq 100); do curl -s {at} && exit 0; sleep 0.1; done; exit 1");
    let out = run_env(&sandbox, &format!("cat left.txt $HOME/note; {fetch}"), &env).await;
    assert_eq!(stdout(&out), "left\nnoted\nstill serving", "{}", text(&out));

    sandbox.stop_process(server).await.unwrap();
    assert!(sandbox.processes().is_empty());
    let out = run(&sandbox, &format!("curl -s {at} || echo stopped")).await;
    assert_eq!(stdout(&out), "stopped", "{}", text(&out));
    sandbox.destroy().await.unwrap();
}

async fn stopping_a_connection_ends_its_background(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("stop", base.path(), &work))
        .await
        .unwrap();
    let mut child = spawn(
        &sandbox,
        &format!("{} & sleep 1000", beating("beat")),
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
            .expect("the connection ends")
            .unwrap();
    })
    .await;
    sandbox.destroy().await.unwrap();
}

async fn a_connection_that_ends_by_itself_ends_its_background(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("leaves", base.path(), &work))
        .await
        .unwrap();
    let mut child = spawn(
        &sandbox,
        &format!(
            "{} & until [ -e leave ]; do sleep 0.05; done; exit 7",
            beating("beat")
        ),
        &base_env(&sandbox),
    );
    assert_stops(&work.join("beat"), async {
        std::fs::write(work.join("leave"), "").unwrap();
        let left = tokio::time::timeout(Duration::from_secs(10), child.wait());
        let status = left.await.expect("the connection ends").unwrap();
        assert_eq!(status.code(), Some(7));
    })
    .await;
    sandbox.destroy().await.unwrap();
}

async fn destroy_ends_everything(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("destroy", base.path(), &work))
        .await
        .unwrap();
    let double_fork = |file: &str| {
        format!("{DETACHED} sh -c '(while :; do echo x >> {file}; sleep 0.05; done) &'; sleep 1000")
    };
    sandbox
        .start_process(sh(&double_fork("owned")), base_env(&sandbox), None)
        .await
        .unwrap();
    let _lease = spawn(&sandbox, &double_fork("driven"), &base_env(&sandbox));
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

async fn endpoints_reach_the_host(backend: &dyn Backend) {
    let (proxy, mut proxied) = server("proxied").await;
    let (tools, mut tooled) = server("tooled").await;
    let (hooks, mut hooked) = server("hooked").await;
    let base = scratch();
    let work = dir(base.path().join("work"));
    let mut spec = spec("endpoints", base.path(), &work);
    spec.endpoints = vec![proxy, tools];
    let sandbox = backend.create(spec).await.unwrap();
    let hooks = sandbox.forward(hooks).await.unwrap();
    let (proxy, tools) = (
        sandbox.endpoint(proxy).expect("the proxy is mapped"),
        sandbox.endpoint(tools).expect("the tools are mapped"),
    );
    let mut env = base_env(&sandbox);
    env.push(("http_proxy".into(), format!("http://{proxy}")));
    env.push(("no_proxy".into(), "127.0.0.1".into()));
    let script = format!(
        "curl -s http://example.invalid/hello; echo; curl -s http://{tools}/connections/d1/mcp; echo; curl -s -X POST http://{}/hook/Stop",
        hooks.inside()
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

async fn a_dropped_mapping_frees_its_address_inside(backend: &dyn Backend) {
    let (route, _) = server("routed").await;
    let (other, _) = server("other").await;
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("unmap", base.path(), &work))
        .await
        .unwrap();
    let fetch = |at: SocketAddr| format!("curl -s -m 5 http://{at}/ || echo refused");
    let first = sandbox.forward(route).await.unwrap();
    let was = first.inside();
    assert_eq!(stdout(&run(&sandbox, &fetch(was)).await), "routed");
    drop(first);
    assert_eq!(stdout(&run(&sandbox, &fetch(was)).await), "refused");
    let other = sandbox.forward(other).await.unwrap();
    assert_eq!(
        stdout(&run(&sandbox, &fetch(other.inside())).await),
        "other"
    );
    let again = sandbox
        .forward(route)
        .await
        .expect("the address is mapped again");
    assert_eq!(
        stdout(&run(&sandbox, &fetch(again.inside())).await),
        "routed"
    );
    sandbox.destroy().await.unwrap();
}

async fn addresses_inside_are_the_hosts_own(backend: &dyn Backend) {
    let (route, _) = server("routed").await;
    let (tools, _) = server("tooled").await;
    let base = scratch();
    let work = dir(base.path().join("work"));
    let mut spec = spec("same", base.path(), &work);
    spec.endpoints = vec![tools];
    let sandbox = backend.create(spec).await.unwrap();
    assert_eq!(sandbox.forward(route).await.unwrap().inside(), route);
    assert_eq!(sandbox.endpoint(tools), Some(tools));
    let started = sandbox
        .start_process(sh("sleep 30"), base_env(&sandbox), Some(8000))
        .await
        .unwrap();
    assert_eq!(started.port, Some(8000));
    sandbox.destroy().await.unwrap();
}

#[cfg(target_os = "macos")]
const PROBE: &str = r#"use IO::Socket::INET;
$| = 1;
for my $asked (@ARGV) {
    my ($op, $port) = split /:/, $asked;
    if ($op eq "connect") {
        my $s = IO::Socket::INET->new(PeerAddr => "127.0.0.1:$port", Timeout => 3);
        if (!$s) { print "$asked ", $! + 0, "\n"; next }
        my $got;
        my $n = sysread($s, $got, 64);
        print "$asked ", (defined $n && $n > 0 ? "answered" : "closed"), "\n";
    } elsif ($op eq "bind") {
        my $s = IO::Socket::INET->new(LocalAddr => "127.0.0.1:$port", Listen => 1, ReuseAddr => 1);
        print "$asked ", ($s ? "bound" : $! + 0), "\n";
    }
}
"#;

#[cfg(target_os = "macos")]
const NOT_PERMITTED: &str = "1";

#[cfg(target_os = "macos")]
async fn greeter() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let _ = s.write_all(b"hello").await;
        }
    });
    addr
}

#[cfg(target_os = "macos")]
async fn probe(sandbox: &x100_sandbox::Sandbox, asked: &[String]) -> Vec<String> {
    let script = sandbox.worktree().join("probe.pl");
    std::fs::write(&script, PROBE).unwrap();
    let out = run(sandbox, &format!("perl probe.pl {}", asked.join(" "))).await;
    let lines: Vec<String> = stdout(&out).lines().map(str::to_owned).collect();
    assert_eq!(lines.len(), asked.len(), "{}", text(&out));
    lines
}

#[cfg(target_os = "macos")]
async fn an_agent_reaches_only_the_daemons_ports_and_its_own(backend: &dyn Backend) {
    let routed = greeter().await;
    let elsewhere = greeter().await;
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("ports", base.path(), &work))
        .await
        .unwrap();
    let route = sandbox.forward(routed).await.unwrap();
    let ended = sandbox.forward(routed).await.unwrap();
    let unleased = ended.inside().port();
    drop(ended);
    let daemons = route.inside().port();
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let asked: Vec<String> = [
        format!("connect:{daemons}"),
        format!("connect:{unleased}"),
        format!("connect:{}", elsewhere.port()),
        format!("bind:{daemons}"),
        format!("bind:{free}"),
        "bind:0".to_owned(),
    ]
    .into();
    let got = probe(&sandbox, &asked).await;
    let expected: Vec<String> = [
        "answered",
        "closed",
        NOT_PERMITTED,
        NOT_PERMITTED,
        NOT_PERMITTED,
        NOT_PERMITTED,
    ]
    .iter()
    .zip(&asked)
    .map(|(e, a)| format!("{a} {e}"))
    .collect();
    assert_eq!(got, expected);

    let server = sandbox
        .start_process(
            sh(r#"exec perl -MIO::Socket::INET -e '$l = IO::Socket::INET->new(LocalAddr => "127.0.0.1:$ENV{PORT}", Listen => 5) or die $!; while ($c = $l->accept) { print $c "own" }'"#),
            base_env(&sandbox),
            Some(3000),
        )
        .await
        .unwrap();
    let own = server.port.expect("a port to serve on");
    assert_eq!(server.exposed.unwrap().port(), own);
    assert_eq!(fetch_raw(server.exposed.unwrap()).await, "own");
    let got = probe(&sandbox, &[format!("connect:{own}")]).await;
    assert_eq!(got, [format!("connect:{own} answered")]);
    drop(route);
    sandbox.destroy().await.unwrap();
}

#[cfg(target_os = "macos")]
async fn fetch_raw(at: SocketAddr) -> String {
    for _ in 0..100 {
        if let Ok(mut s) = tokio::net::TcpStream::connect(at).await {
            let mut got = vec![0u8; 16];
            if let Ok(n) = s.read(&mut got).await
                && n > 0
            {
                return String::from_utf8_lossy(&got[..n]).into_owned();
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("nothing answered at {at}");
}

#[cfg(target_os = "macos")]
async fn sandboxes_reach_none_of_each_others_ports(backend: &dyn Backend) {
    let routed = greeter().await;
    let base = scratch();
    let (a_work, b_work) = (dir(base.path().join("a")), dir(base.path().join("b")));
    let a = backend
        .create(spec("ports-a", base.path(), &a_work))
        .await
        .unwrap();
    let b = backend
        .create(spec("ports-b", base.path(), &b_work))
        .await
        .unwrap();
    let a_route = a.forward(routed).await.unwrap();
    let b_route = b.forward(routed).await.unwrap();
    let a_server = a
        .start_process(
            sh(r#"exec perl -MIO::Socket::INET -e '$l = IO::Socket::INET->new(LocalAddr => "127.0.0.1:$ENV{PORT}", Listen => 5) or die $!; while ($c = $l->accept) { print $c "a" }'"#),
            base_env(&a),
            Some(3000),
        )
        .await
        .unwrap();
    let a_serves = a_server.port.unwrap();
    assert_eq!(fetch_raw(a_server.exposed.unwrap()).await, "a");
    let asked: Vec<String> = [
        format!("connect:{}", b_route.inside().port()),
        format!("connect:{}", a_route.inside().port()),
        format!("connect:{a_serves}"),
    ]
    .into();
    let got = probe(&b, &asked).await;
    assert_eq!(
        got,
        [
            format!("{} answered", asked[0]),
            format!("{} {NOT_PERMITTED}", asked[1]),
            format!("{} {NOT_PERMITTED}", asked[2]),
        ]
    );
    a.destroy().await.unwrap();
    b.destroy().await.unwrap();
}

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

async fn terminal_reaches_inside(backend: &dyn Backend) {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let sandbox = backend
        .create(spec("tty", base.path(), &work))
        .await
        .unwrap();
    let line = sandbox.wrap().apply(sh(
        "test -t 0 && test -t 1 && stty -echo raw && stty sane && echo has-a-terminal",
    ));
    let quoted: Vec<String> = std::iter::once(line.program.into_os_string())
        .chain(line.args)
        .map(|a| format!("'{}'", a.to_string_lossy().replace('\'', "'\\''")))
        .collect();
    let args: Vec<String> = if cfg!(target_os = "macos") {
        ["-q", "/dev/null", "/bin/sh", "-c", &quoted.join(" ")]
            .map(String::from)
            .to_vec()
    } else {
        ["-qec", &quoted.join(" "), "/dev/null"]
            .map(String::from)
            .to_vec()
    };
    let out = tokio::process::Command::new("script")
        .args(args)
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

async fn host_reaches_a_socket_inside(backend: &dyn Backend) {
    let Some((node, node_bin)) = node() else {
        panic!("node is not installed on this machine");
    };
    let base = scratch();
    let work = dir(base.path().join("work"));
    let mut spec = spec("socket", base.path(), &work);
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
    let logs: Vec<String> = sandbox
        .processes()
        .iter()
        .map(|p| std::fs::read_to_string(&p.log).unwrap_or_default())
        .collect();
    assert_eq!(said, "from inside", "the server said: {logs:?}");
    sandbox.destroy().await.unwrap();
}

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

async fn a_served_port_is_reachable_on_the_hosts_loopback_only(backend: &dyn Backend) {
    let base = scratch();
    let (a, a_env) = node_sandbox(backend, base.path(), "expose-a").await;
    let (b, b_env) = node_sandbox(backend, base.path(), "expose-b").await;
    let first = a
        .start_process(sh(&serve_on_port("from a")), a_env.clone(), Some(18080))
        .await
        .unwrap();
    let second = b
        .start_process(sh(&serve_on_port("from b")), b_env, Some(18080))
        .await
        .unwrap();
    let (at_a, at_b) = (first.exposed.unwrap(), second.exposed.unwrap());
    assert!(first.port.is_some() && second.port.is_some());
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

    a.stop_process(first.id).await.unwrap();
    closed(at_a).await;
    assert_eq!(fetch(at_b, "/quit").await, "from b");
    assert_eq!(second.exit.wait().await, Some(3));
    closed(at_b).await;
    let listed = b.processes();
    assert!(
        !listed[0].running && listed[0].exposed.is_none(),
        "{listed:?}"
    );
    let third = a
        .start_process(sh(&serve_on_port("again")), a_env, Some(18080))
        .await
        .unwrap();
    let at = third.exposed.unwrap();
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
    let Some((node, node_bin)) = node() else {
        panic!("node is not installed on this machine");
    };
    let work = dir(base.join(test));
    let mut spec = spec(test, base, &work);
    spec.programs = node;
    let sandbox = backend.create(spec).await.unwrap();
    let mut env = base_env(&sandbox);
    env[0].1 = format!("{}:/usr/bin:/bin", node_bin.display());
    (sandbox, env)
}

fn serve_on_port(body: &str) -> String {
    format!(
        "exec node -e \"require('http').createServer((q,s)=>s.end('{body}',q.url==='/quit'?()=>process.exit(3):undefined)).listen(Number(process.env.PORT),'127.0.0.1')\""
    )
}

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

async fn closed(at: SocketAddr) {
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(at).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{at} still takes connections");
}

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
            found.push(match u32::from_str_radix(ip, 16) {
                Ok(word) if ip.len() == 8 => Ipv4Addr::from(word.to_ne_bytes()).to_string(),
                _ => ip.to_owned(),
            });
        }
    }
    found
}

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
    let p = private(&bubblewrap(), &git, &wt, &branch);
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
    let real = project.join(".git");
    for m in &mounts {
        if m.path.starts_with(&real)
            && m.path != real.join("worktrees").join(x100_store::short_id(agent))
        {
            assert!(m.path.starts_with(&admin), "{m:?}");
        }
    }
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
