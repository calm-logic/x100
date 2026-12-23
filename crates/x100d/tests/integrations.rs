mod common;
#[path = "integrations/rig.rs"]
mod rig;
mod standin;

use common::WAIT;
use rig::*;
use standin::homebox::{ACCOUNT, DEVICE_TOKEN, DOMAIN, Spec, head};
use x100_core::action::ActionState;
use x100_core::credential::Projects;
use x100_core::integration::{GitHubWay, HomeboxWay};
use x100_proto::{ErrorCode, GitHubConnecting, GitHubMethod, Integration};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn use_local_is_offered_first_and_connects_with_no_key_typed() {
    let mut r = Rig::start(Has {
        local: true,
        gh: false,
        client_id: false,
    })
    .await;
    let listed = r.client.list_integrations().await.unwrap();
    assert_eq!(listed.homebox.local, Some(r.hb.address()));
    assert_eq!(listed.homebox.default_way, HomeboxWay::Local);
    assert_eq!(listed.homebox.connected, None);
    assert!(listed.github.ways.is_empty() && listed.github.default_way.is_none());
    let (why, _) = code(
        r.client
            .connect_github(GitHubMethod::DeviceFlow)
            .await
            .unwrap_err(),
    );
    assert_eq!(why, ErrorCode::Unavailable, "no OAuth app, no sign-in");

    let connected = r.client.connect_local_homebox().await.unwrap().connection;
    assert_eq!(connected.way, HomeboxWay::Local);
    assert_eq!(connected.address, r.hb.address());
    assert_eq!(connected.primary_domain.as_deref(), Some(DOMAIN));
    assert_eq!(connected.github_accounts, [ACCOUNT]);
    assert_eq!(
        r.ran("docker")
            .iter()
            .filter(|l| l.starts_with("exec"))
            .collect::<Vec<_>>(),
        ["exec -w /srv homebox-admin python -c"]
    );
    let me =
        r.hb.received()
            .into_iter()
            .find(|q| q.path == "/api/auth/me")
            .unwrap();
    assert_eq!(me.authorization, Some(format!("Bearer {LOCAL_KEY}")));
    let credential = r
        .client
        .wait_for(WAIT, |s| {
            s.daemon
                .credentials()
                .find(|c| c.credential.reference == connected.credential)
                .map(|c| c.credential.clone())
        })
        .await
        .unwrap();
    let authority = format!("127.0.0.1:{}", r.hb.port);
    assert_eq!(credential.scope.hosts, [authority].into());
    assert_eq!(
        credential.scope.projects,
        Projects::Only(Default::default())
    );
    let projects = r.client.homebox_projects().await.unwrap();
    assert!(projects.projects.is_empty());
    no_key_anywhere(&r, &[LOCAL_KEY]).await;

    r.restart().await;
    assert!(r.client.homebox_projects().await.is_ok());
    r.client
        .disconnect_integration(Integration::Homebox)
        .await
        .unwrap();
    r.client
        .wait_for(WAIT, |s| {
            (s.daemon.settings().homebox.is_none() && s.daemon.credentials().count() == 0)
                .then_some(())
        })
        .await
        .expect("disconnect removes the homebox setting and its credential");
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_local_homebox_the_builder_gives_a_host_and_a_key() {
    let mut r = Rig::start(Has {
        local: false,
        gh: false,
        client_id: true,
    })
    .await;
    let listed = r.client.list_integrations().await.unwrap();
    assert_eq!(listed.homebox.local, None);
    assert_eq!(listed.homebox.default_way, HomeboxWay::Address);
    assert_eq!(listed.github.ways, [GitHubMethod::DeviceFlow]);
    let (why, _) = code(r.client.connect_local_homebox().await.unwrap_err());
    assert_eq!(why, ErrorCode::Rejected);
    assert!(r.ran("docker").is_empty(), "nothing was minted");

    let remote = format!("https://{REMOTE_HOST}");
    for (address, key, says) in [
        (
            remote.as_str(),
            "hbk_not_one_this_homebox_made_00",
            "refused the key",
        ),
        (remote.as_str(), READ_KEY, "can only read"),
        ("http://homebox.x100.test", EDIT_KEY, "plain HTTP"),
    ] {
        let (why, message) = code(r.client.connect_homebox_at(address, key).await.unwrap_err());
        assert_eq!(why, ErrorCode::Rejected, "{message}");
        assert!(message.contains(says), "{message}");
    }
    let connected = r
        .client
        .connect_homebox_at(&remote, EDIT_KEY)
        .await
        .unwrap()
        .connection;
    assert_eq!(connected.way, HomeboxWay::Address);
    assert_eq!(connected.address, remote);
    let seen = r.hb.received();
    let me = seen.iter().rfind(|q| q.path == "/api/auth/me").unwrap();
    assert_eq!(me.host, REMOTE_HOST);
    assert_eq!(me.authorization, Some(format!("Bearer {EDIT_KEY}")));
    let hosts = r
        .client
        .wait_for(WAIT, |s| {
            s.daemon
                .credentials()
                .any(|c| c.credential.reference == connected.credential)
                .then(|| {
                    s.daemon
                        .credentials()
                        .map(|c| c.credential.scope.hosts.clone())
                        .collect::<Vec<_>>()
                })
        })
        .await
        .unwrap();
    assert_eq!(
        hosts,
        [[REMOTE_HOST.to_owned()].into()],
        "refused keys are not kept"
    );

    let approve = r
        .client
        .connect_github(GitHubMethod::DeviceFlow)
        .await
        .unwrap();
    assert_eq!(
        approve,
        GitHubConnecting::Approve {
            user_code: "WDJB-MJHT".into(),
            verification_uri: "https://github.com/login/device".into(),
        }
    );
    let github = r
        .client
        .wait_for(WAIT, |s| s.daemon.settings().github.clone())
        .await
        .unwrap();
    assert_eq!(github.account, ACCOUNT);
    assert!(matches!(github.way, GitHubWay::DeviceFlow { .. }));
    let p = project(&r, "signed-in").await;
    let (why, message) = code(r.client.deploy(p.id, None).await.unwrap_err());
    assert_eq!(why, ErrorCode::WrongState);
    assert!(message.contains("local gh"), "{message}");
    no_key_anywhere(&r, &[EDIT_KEY, READ_KEY, DEVICE_TOKEN]).await;
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_is_linked_from_settings_and_by_the_lead_by_name_and_the_link_survives_a_restart()
{
    let mut r = Rig::start(Has {
        local: true,
        gh: false,
        client_id: false,
    })
    .await;
    r.hb.project(Spec::managed("foobar", true));
    r.hb.project(Spec::managed("shop", true));
    r.hb.project(Spec {
        managed: false,
        ..Spec::managed("draft", true)
    });
    r.connect_local().await;
    let p = project(&r, "linked").await;

    let link = r.client.link_homebox(p.id, "shop", None).await.unwrap();
    assert_eq!(link.repo_full_name, format!("{ACCOUNT}/shop"));
    assert_eq!(link.environment, "production");
    assert_eq!(link.instance, r.hb.address());
    let (_, message) = code(
        r.client
            .link_homebox(p.id, "draft", None)
            .await
            .unwrap_err(),
    );
    assert!(message.contains("does not manage"), "{message}");
    r.client.unlink_homebox(p.id).await.unwrap();
    r.client
        .wait_for(WAIT, |s| {
            s.projects
                .get(&p.id)?
                .project()?
                .homebox
                .is_none()
                .then_some(())
        })
        .await
        .unwrap();

    say(&r, &p, "LINK\nHomebox: foobaz").await;
    let choices = lead_saw(&r, &p, "Choose one of").await;
    assert!(choices.contains("foobar (builder/foobar)"), "{choices}");
    say(&r, &p, "LINK\nHomebox: FooBar").await;
    let link = r
        .client
        .wait_for(WAIT, |s| s.projects.get(&p.id)?.project()?.homebox.clone())
        .await
        .unwrap();
    assert_eq!(link.project_name, "foobar");

    r.restart().await;
    let after = r
        .client
        .wait_for(WAIT, |s| s.projects.get(&p.id)?.project()?.homebox.clone())
        .await
        .unwrap();
    assert_eq!(after, link);
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_github_a_deploy_is_refused_with_the_reason() {
    let mut r = Rig::start(Has {
        local: true,
        gh: false,
        client_id: false,
    })
    .await;
    r.hb.project(Spec::managed("foobar", false));
    r.connect_local().await;
    let p = project(&r, "local-only").await;
    commit(&p, "<h1>hello</h1>");
    r.client.link_homebox(p.id, "foobar", None).await.unwrap();

    say(&r, &p, "DEPLOY").await;
    let refused = lead_saw(&r, &p, "GitHub is not connected").await;
    assert!(refused.contains("Settings"), "{refused}");
    assert!(
        state(&r, &p)
            .actions()
            .all(|a| a.state != ActionState::Held),
        "nothing is put to the builder that could not be done"
    );
    let (why, message) = code(r.client.deploy(p.id, None).await.unwrap_err());
    assert_eq!(why, ErrorCode::WrongState);
    assert!(message.contains("GitHub is not connected"), "{message}");
    assert_eq!(
        head(&r.remotes, "builder/foobar"),
        None,
        "nothing was pushed"
    );
    assert_eq!(r.hb.deploy_calls("foobar"), 0);
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deploy_from_the_chat_waits_for_approve_and_the_lead_is_told_the_address_or_why_not() {
    let mut r = Rig::start(Has {
        local: true,
        gh: true,
        client_id: false,
    })
    .await;
    r.hb.project(Spec::managed("foobar", false));
    r.hb.project(Spec {
        fails: true,
        ..Spec::managed("broken", false)
    });
    r.hb.project(Spec {
        crashes: true,
        ..Spec::managed("crashy", false)
    });
    r.connect_local().await;
    let listed = r.client.list_integrations().await.unwrap();
    assert_eq!(listed.github.default_way, Some(GitHubMethod::LocalGh));
    let connected = r
        .client
        .connect_github(GitHubMethod::LocalGh)
        .await
        .unwrap();
    assert_eq!(
        connected,
        GitHubConnecting::Connected {
            account: ACCOUNT.into()
        }
    );
    let p = project(&r, "site").await;
    let page = commit(&p, "<h1>hello</h1>");
    r.client.link_homebox(p.id, "foobar", None).await.unwrap();

    say(&r, &p, "DEPLOY").await;
    let refused = lead_saw(&r, &p, "remote repository is off").await;
    assert!(refused.contains("update_project_settings"), "{refused}");
    let (why, msg) = code(r.client.deploy(p.id, None).await.unwrap_err());
    assert_eq!(why, ErrorCode::WrongState);
    assert!(msg.contains("remote repository is off"), "{msg}");

    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p.id,
            change: x100_core::project::SettingChange::RemoteRepo(true),
        })
        .await
        .unwrap();

    say(&r, &p, "DEPLOY").await;
    let held = deploy_action(&r, &p, ActionState::Held, &[]).await;
    assert!(
        held.classification
            .as_ref()
            .unwrap()
            .why
            .contains("tool.deploy"),
        "{:?}",
        held.classification
    );
    assert_eq!(
        head(&r.remotes, "builder/foobar"),
        Some(page.clone()),
        "enabling remote_repo reused the linked Homebox repo and pushed main"
    );
    assert_eq!(r.hb.deploy_calls("foobar"), 0, "no deploy before Approve");
    approve(&r, &p, held.action.id).await;
    deploy_action(&r, &p, ActionState::CarriedOut, &[]).await;
    let mut before = vec![held.action.id];
    let told = lead_saw(&r, &p, "live at https://foobar.box.x100.test").await;
    assert!(told.contains("Approved"), "{told}");
    assert_eq!(head(&r.remotes, "builder/foobar"), Some(page.clone()));
    assert_eq!(
        r.hb.deploy_calls("foobar"),
        1,
        "auto_deploy is off: asked once"
    );
    assert_eq!(r.hb.deployments_of("foobar", &page).len(), 1);

    for (name, why) in [
        ("broken", "Missing script"),
        ("crashy", "crashing over and over"),
    ] {
        r.client.link_homebox(p.id, name, None).await.unwrap();
        say(&r, &p, "DEPLOY").await;
        let held = deploy_action(&r, &p, ActionState::Held, &before).await;
        approve(&r, &p, held.action.id).await;
        deploy_action(&r, &p, ActionState::Failed, &before).await;
        before.push(held.action.id);
        let told = lead_saw(&r, &p, why).await;
        assert!(told.contains("The deploy failed"), "{told}");
    }

    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p.id,
            change: x100_core::project::SettingChange::AskMeAbout(
                x100_core::action::AskMeAbout::Nothing,
            ),
        })
        .await
        .unwrap();
    let again = commit(&p, "<h1>again</h1>");
    r.client.link_homebox(p.id, "foobar", None).await.unwrap();
    say(&r, &p, "DEPLOY").await;
    let done = deploy_action(&r, &p, ActionState::CarriedOut, &before).await;
    assert!(done.decided.is_none(), "never held");
    let told = lead_saw(&r, &p, "carried out in the background is done").await;
    assert!(
        told.contains("live at https://foobar.box.x100.test"),
        "{told}"
    );
    assert_eq!(head(&r.remotes, "builder/foobar"), Some(again));
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_with_no_repository_is_published_added_linked_and_deployed() {
    let mut r = Rig::start(Has {
        local: true,
        gh: true,
        client_id: false,
    })
    .await;
    r.connect_local().await;
    r.client
        .connect_github(GitHubMethod::LocalGh)
        .await
        .unwrap();
    let p = project(&r, "fresh").await;
    let page = commit(&p, "<h1>fresh</h1>");

    say(&r, &p, "ENABLE REMOTE").await;
    let enabled = lead_saw(&r, &p, "\"remote_repo\":true").await;
    assert!(enabled.contains("builder/fresh"), "{enabled}");
    assert!(
        r.ran("gh")
            .contains(&"repo create builder/fresh --private --disable-wiki".to_owned()),
        "{:?}",
        r.ran("gh")
    );
    assert_eq!(head(&r.remotes, "builder/fresh"), Some(page.clone()));

    say(&r, &p, "UPSERT HOMEBOX").await;
    let upserted = lead_saw(&r, &p, "\"homebox_project\":\"fresh\"").await;
    assert!(upserted.contains("\"environments\""), "{upserted}");
    assert!(r.hb.managed("fresh"));

    say(&r, &p, "DEPLOY").await;
    let held = deploy_action(&r, &p, ActionState::Held, &[]).await;
    assert!(
        held.classification
            .as_ref()
            .unwrap()
            .why
            .contains("tool.deploy"),
        "{:?}",
        held.classification
    );
    approve(&r, &p, held.action.id).await;
    deploy_action(&r, &p, ActionState::CarriedOut, &[]).await;
    lead_saw(&r, &p, "live at https://fresh.box.x100.test").await;
    assert_eq!(head(&r.remotes, "builder/fresh"), Some(page.clone()));
    assert!(r.hb.managed("fresh"));
    assert_eq!(r.hb.deployments_of("fresh", &page).len(), 1);
    let s = state(&r, &p);
    let project = s.project().unwrap();
    assert!(project.settings.remote_repo);
    assert_eq!(project.repository.as_deref(), Some("builder/fresh"));
    assert_eq!(
        project.homebox.as_ref().map(|l| l.repo_full_name.as_str()),
        Some("builder/fresh")
    );
    let prod_env = s
        .environments()
        .find(|e| {
            matches!(
                &e.kind,
                x100_core::environment::EnvironmentKind::Homebox { environment, .. }
                    if environment == "production"
            )
        })
        .expect("Homebox production environment synced");
    assert_eq!(
        prod_env.url.as_deref(),
        Some("https://fresh.box.x100.test"),
        "synced Homebox production URL"
    );
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_repo_toggle_creates_private_repo_once_and_auto_pulls_and_pushes() {
    let mut r = Rig::start(Has {
        local: true,
        gh: true,
        client_id: false,
    })
    .await;
    r.connect_local().await;
    r.client
        .connect_github(GitHubMethod::LocalGh)
        .await
        .unwrap();
    let p = project(&r, "autosync").await;
    let initial = commit(&p, "<h1>initial</h1>");

    say(&r, &p, "UPSERT HOMEBOX").await;
    lead_saw(&r, &p, "remote repository is off").await;

    say(&r, &p, "ENABLE REMOTE").await;
    lead_saw(&r, &p, "\"remote_repo\":true").await;
    let creates = || {
        r.ran("gh")
            .into_iter()
            .filter(|l| l.starts_with("repo create builder/autosync"))
            .count()
    };
    assert_eq!(creates(), 1);
    assert_eq!(head(&r.remotes, "builder/autosync"), Some(initial.clone()));

    say(&r, &p, "DISABLE REMOTE").await;
    r.client
        .wait_for(WAIT, |s| {
            let proj = s.projects.get(&p.id)?.project()?;
            (!proj.settings.remote_repo).then_some(())
        })
        .await
        .unwrap();
    assert_eq!(
        state(&r, &p).project().unwrap().repository.as_deref(),
        Some("builder/autosync")
    );

    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p.id,
            change: x100_core::project::SettingChange::RemoteRepo(true),
        })
        .await
        .unwrap();
    assert_eq!(creates(), 1, "re-enabling does not recreate the repository");

    let git_in = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=other", "-c", "user.email=other@x100.test"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let p_sync = project(&r, "autosync2").await;
    let init2 = commit(&p_sync, "<h1>initial</h1>");
    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p_sync.id,
            change: x100_core::project::SettingChange::RemoteRepo(true),
        })
        .await
        .unwrap();
    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p_sync.id,
            change: x100_core::project::SettingChange::AskMeAbout(
                x100_core::action::AskMeAbout::Nothing,
            ),
        })
        .await
        .unwrap();
    let clone2 = r.env.dir.path().join("other-clone-2");
    let bare2 = r.remotes.join("builder/autosync2.git");
    let out = std::process::Command::new("git")
        .args([
            "clone",
            "-q",
            &bare2.to_string_lossy(),
            &clone2.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "clone2 failed: {out:?}");
    std::fs::write(clone2.join("REMOTE.txt"), "from remote\n").unwrap();
    git_in(&clone2, &["add", "REMOTE.txt"]);
    git_in(&clone2, &["commit", "-q", "-m", "remote commit"]);
    git_in(&clone2, &["push", "-q", "origin", "main"]);
    let remote_head2 = git_in(&clone2, &["rev-parse", "HEAD"]);
    assert_ne!(remote_head2, init2);

    say(&r, &p_sync, "ONLY CHANGE").await;
    let until = std::time::Instant::now() + WAIT;
    let pushed = loop {
        if let Some(h) = head(&r.remotes, "builder/autosync2")
            && h != remote_head2
            && h != init2
        {
            break h;
        }
        assert!(
            std::time::Instant::now() < until,
            "main was never auto-pushed to builder/autosync2 (remote={:?}, local={:?}, tasks={:?})",
            head(&r.remotes, "builder/autosync2"),
            std::process::Command::new("git")
                .arg("-C")
                .arg(&p_sync.dir)
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()),
            state(&r, &p_sync)
                .tasks()
                .map(|t| (t.task.title.clone(), t.state.clone()))
                .collect::<Vec<_>>(),
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    let show = |file: &str| {
        let out = std::process::Command::new("git")
            .arg("--git-dir")
            .arg(&bare2)
            .args(["show", &format!("{pushed}:{file}")])
            .output()
            .unwrap();
        assert!(out.status.success(), "git show {pushed}:{file}: {out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(show("REMOTE.txt"), "from remote\n");
    assert_eq!(show("index.html"), "<h1>changed</h1>");
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_asked_with_its_deploy_is_deployed_once_it_is_on_main() {
    let mut r = Rig::start(Has {
        local: true,
        gh: true,
        client_id: false,
    })
    .await;
    r.connect_local().await;
    r.client
        .connect_github(GitHubMethod::LocalGh)
        .await
        .unwrap();
    let p = project(&r, "changed").await;
    commit(&p, "<h1>before</h1>");
    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p.id,
            change: x100_core::project::SettingChange::RemoteRepo(true),
        })
        .await
        .unwrap();

    say(&r, &p, "CHANGE AND DEPLOY").await;
    let told = lead_saw(&r, &p, "If the builder asked for a deploy").await;
    assert!(told.contains("call `deploy` now"), "{told}");
    let held = deploy_action(&r, &p, ActionState::Held, &[]).await;
    approve(&r, &p, held.action.id).await;
    deploy_action(&r, &p, ActionState::CarriedOut, &[]).await;
    let live = lead_saw(&r, &p, "Address: https://changed.box.x100.test").await;
    assert!(
        live.contains("live at https://changed.box.x100.test"),
        "{live}"
    );
    let pushed = head(&r.remotes, "builder/changed").expect("main was pushed");
    let shipped = std::process::Command::new("git")
        .arg("--git-dir")
        .arg(r.remotes.join("builder/changed.git"))
        .args(["show", &format!("{pushed}:index.html")])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&shipped.stdout),
        "<h1>changed</h1>",
        "the change itself was deployed"
    );
    assert_eq!(r.hb.deployments_of("changed", &pushed).len(), 1);
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_auto_deploy_settings_follow_the_rule_and_never_deploy_twice() {
    let mut r = Rig::start(Has {
        local: true,
        gh: true,
        client_id: false,
    })
    .await;
    r.hb.project(Spec::managed("auto", true));
    r.hb.project(Spec::managed("manual", false));
    r.connect_local().await;
    r.client
        .connect_github(GitHubMethod::LocalGh)
        .await
        .unwrap();
    let p = project(&r, "rules").await;

    let first = commit(&p, "<h1>one</h1>");
    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p.id,
            change: x100_core::project::SettingChange::RemoteRepo(true),
        })
        .await
        .unwrap();
    r.client.link_homebox(p.id, "auto", None).await.unwrap();
    let done = r.client.deploy(p.id, None).await.unwrap();
    assert_eq!(done.address.as_deref(), Some("https://auto.box.x100.test"));
    assert_eq!(done.commit, first);
    assert_eq!(r.hb.deploy_calls("auto"), 0);
    assert_eq!(r.hb.deployments_of("auto", &first).len(), 1);
    r.client.deploy(p.id, None).await.unwrap();
    assert_eq!(r.hb.deploy_calls("auto"), 0);
    assert_eq!(r.hb.deployments_of("auto", &first).len(), 1);

    let second = commit(&p, "<h1>two</h1>");
    r.client.link_homebox(p.id, "manual", None).await.unwrap();
    let done = r.client.deploy(p.id, None).await.unwrap();
    assert_eq!(done.commit, second);
    assert_eq!(r.hb.deploy_calls("manual"), 1);
    assert_eq!(r.hb.deployments_of("manual", &second).len(), 1);
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deploy_cut_off_by_the_daemon_stopping_fails_when_it_starts_again() {
    let mut r = Rig::start(Has {
        local: true,
        gh: true,
        client_id: false,
    })
    .await;
    r.hb.project(Spec {
        stalls: true,
        ..Spec::managed("slow", false)
    });
    r.connect_local().await;
    r.client
        .connect_github(GitHubMethod::LocalGh)
        .await
        .unwrap();
    let p = project(&r, "cut-off").await;
    commit(&p, "<h1>slow</h1>");
    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p.id,
            change: x100_core::project::SettingChange::RemoteRepo(true),
        })
        .await
        .unwrap();
    r.client.link_homebox(p.id, "slow", None).await.unwrap();
    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p.id,
            change: x100_core::project::SettingChange::AskMeAbout(
                x100_core::action::AskMeAbout::Nothing,
            ),
        })
        .await
        .unwrap();
    say(&r, &p, "DEPLOY").await;
    let going = deploy_action(&r, &p, ActionState::Allowed, &[]).await;
    let until = std::time::Instant::now() + common::WAIT;
    while r.hb.deploy_calls("slow") == 0 {
        assert!(
            std::time::Instant::now() < until,
            "the deploy never asked Homebox"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    r.restart().await;
    let ended = deploy_action(&r, &p, ActionState::Failed, &[]).await;
    assert_eq!(ended.action.id, going.action.id);
    assert!(ended.error.unwrap().contains("the daemon stopped"));
    lead_saw(&r, &p, "the daemon stopped before").await;
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn archive_unarchive_and_delete_project_respects_remote_cleanup_scope() {
    let mut r = Rig::start(Has {
        local: true,
        gh: true,
        client_id: false,
    })
    .await;
    r.hb.project(Spec::managed("keep-remote", false));
    r.hb.project(Spec::managed("drop-remote", false));
    r.connect_local().await;
    r.client
        .connect_github(GitHubMethod::LocalGh)
        .await
        .unwrap();

    let p_keep = project(&r, "keep-remote").await;
    commit(&p_keep, "<h1>keep</h1>");
    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p_keep.id,
            change: x100_core::project::SettingChange::RemoteRepo(true),
        })
        .await
        .unwrap();
    r.client
        .link_homebox(p_keep.id, "keep-remote", None)
        .await
        .unwrap();
    std::fs::create_dir_all(p_keep.dir.join(".x100")).unwrap();
    std::fs::write(p_keep.dir.join(".x100/meta"), "x100").unwrap();

    let p_drop = project(&r, "drop-remote").await;
    commit(&p_drop, "<h1>drop</h1>");
    r.client
        .request(x100_proto::ChangeProjectSetting {
            project: p_drop.id,
            change: x100_core::project::SettingChange::RemoteRepo(true),
        })
        .await
        .unwrap();
    r.client
        .link_homebox(p_drop.id, "drop-remote", None)
        .await
        .unwrap();
    std::fs::create_dir_all(p_drop.dir.join(".x100")).unwrap();
    std::fs::write(p_drop.dir.join(".x100/meta"), "x100").unwrap();

    r.client.archive_project(p_keep.id, true).await.unwrap();
    r.client
        .wait_for(WAIT, |s| {
            s.daemon.project(p_keep.id)?.archived.then_some(())
        })
        .await
        .expect("project archived in daemon state");
    let listed = r
        .client
        .request(x100_proto::ListProjects {})
        .await
        .unwrap()
        .projects;
    assert!(
        listed
            .iter()
            .find(|p| p.project == p_keep.id)
            .is_some_and(|p| p.archived)
    );
    r.restart().await;
    assert!(
        r.client
            .with_state(|s| s.daemon.project(p_keep.id).is_some_and(|p| p.archived)),
        "archived state survives restart"
    );
    r.client.archive_project(p_keep.id, false).await.unwrap();
    r.client
        .wait_for(WAIT, |s| {
            (!s.daemon.project(p_keep.id)?.archived).then_some(())
        })
        .await
        .expect("project unarchived in daemon state");

    let keep_data = r.env.data.join("projects").join(p_keep.id.to_string());
    assert!(keep_data.exists());
    r.client
        .delete_project(p_keep.id, false, false)
        .await
        .unwrap();
    assert!(!keep_data.exists(), "local daemon project store removed");
    assert!(!p_keep.dir.join(".x100").exists(), "local .x100 removed");
    assert!(
        p_keep.dir.join("index.html").exists(),
        "user source files preserved"
    );
    r.client
        .wait_for(WAIT, |s| {
            (!s.projects.contains_key(&p_keep.id)).then_some(())
        })
        .await
        .expect("deleted project removed from daemon state");
    assert!(
        !r.hb
            .received()
            .iter()
            .any(|q| q.path.contains("/release") && q.path.contains("keep-remote")),
        "default delete does not release Homebox infrastructure"
    );
    assert!(
        !r.ran("gh")
            .iter()
            .any(|l| l.starts_with("repo delete") && l.contains("keep-remote")),
        "default delete does not delete remote GitHub repo"
    );

    let drop_hb_id = r
        .client
        .project(p_drop.id)
        .unwrap()
        .project()
        .unwrap()
        .homebox
        .as_ref()
        .unwrap()
        .project_id
        .clone();
    let drop_data = r.env.data.join("projects").join(p_drop.id.to_string());
    assert!(drop_data.exists());
    r.client
        .delete_project(p_drop.id, true, true)
        .await
        .unwrap();
    assert!(!drop_data.exists(), "local daemon project store removed");
    assert!(!p_drop.dir.join(".x100").exists(), "local .x100 removed");
    let expected_release = format!("/api/projects/{drop_hb_id}/release");
    assert!(
        r.hb.received()
            .iter()
            .any(|q| q.method == "POST" && q.path == expected_release),
        "checked remote infra calls Homebox release ({expected_release}): {:?}",
        r.hb.received()
    );
    assert!(
        r.ran("gh")
            .iter()
            .any(|l| l.starts_with("repo delete") && l.contains("drop-remote")),
        "checked remote repo calls gh repo delete: {:?}",
        r.ran("gh")
    );
    r.daemon.terminate();
}
