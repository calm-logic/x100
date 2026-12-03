//! The shared toolchain through the daemon as a child process on the fake harness, with a real
//! sandbox: the daemon finds the newest long-term Node among `nvm`'s installs and x100's
//! Playwright ready in the builder's cache folder with its Chromium in the builder's Playwright
//! cache,
//! and the chief's sandbox runs that Node first on its `PATH`, is pointed at that Playwright and
//! sees its browsers, and its start pack says both are there. Stand-ins for each, so nothing is
//! fetched: `x100-sandbox`'s `toolchain` test runs the real ones.
//!
//! Before this a sandbox's `node` was whichever came first on the daemon's `PATH`, and its start
//! pack said nothing, so agents probed for a Node and installed a browser of their own.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::available::skip_without_sandbox;
use common::{DaemonProc, Env, WAIT, create_project};
use x100_core::id::AgentId;
use x100_core::transcript::Item;
use x100_proto::ReadTranscript;
use x100_sandbox::toolchain::PLAYWRIGHT;

const PROBE: &str = "echo \"NODE $(command -v node)\"; node --version; \
     echo \"BROWSERS ${PLAYWRIGHT_BROWSERS_PATH:-unset}\"; echo \"MODULES ${NODE_PATH:-unset}\"; \
     echo \"NO-DOWNLOAD ${PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD:-unset}\"; \
     echo \"SEES $(ls \"$PLAYWRIGHT_BROWSERS_PATH\" | xargs)\"; \
     echo \"PACKAGE $(cat \"$NODE_PATH/playwright/package.json\")\"; echo PROBED";

fn script() -> String {
    let probe = PROBE.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ input_contains = "PROBE" }}
repeat = true
steps = [
  {{ run = "{{ {probe}; }} > probe.txt 2>&1" }},
  {{ call = {{ message = {{ to = "builder", body = "probed", attachments = [] }} }} }},
]
"#
    )
}

fn executable(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Node installs as `nvm` keeps them: an old default, the newest long-term one and a newer odd
/// one, each a stand-in that says which it is.
fn nvm(home: &Path) -> PathBuf {
    let versions = home.join(".nvm/versions/node");
    for v in ["v14.18.3", "v40.0.0", "v41.0.0"] {
        executable(
            &versions.join(v).join("bin/node"),
            &format!("#!/bin/sh\necho {v}-standin\n"),
        );
        executable(&versions.join(v).join("bin/npm"), "#!/bin/sh\n");
    }
    versions.join("v40.0.0")
}

/// x100's Playwright as the daemon leaves it once installed in the cache folder `cache`, and the
/// builder's Playwright cache with its Chromium builds complete.
fn playwright(cache: &Path, browsers: &Path) -> PathBuf {
    let prefix = x100_sandbox::toolchain::playwright_prefix(&cache.join("x100/toolchain"));
    let modules = prefix.join("lib/node_modules");
    for package in ["playwright", "@playwright/test"] {
        std::fs::create_dir_all(modules.join(package)).unwrap();
        std::fs::write(
            modules.join(package).join("package.json"),
            format!("{{\"version\":\"{PLAYWRIGHT}\"}}"),
        )
        .unwrap();
    }
    let core = modules.join("playwright/node_modules/playwright-core");
    std::fs::create_dir_all(&core).unwrap();
    std::fs::write(
        core.join("browsers.json"),
        r#"{"browsers":[{"name":"chromium","revision":"1248"},{"name":"chromium-headless-shell","revision":"1248"}]}"#,
    )
    .unwrap();
    for d in ["chromium-1248", "chromium_headless_shell-1248"] {
        std::fs::create_dir_all(browsers.join(d)).unwrap();
        std::fs::write(browsers.join(d).join("INSTALLATION_COMPLETE"), "").unwrap();
    }
    prefix
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chiefs_sandbox_runs_the_shared_node_sees_the_shared_playwright_and_its_pack_says_so() {
    if skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), script()).unwrap();
    let home = env.dir.path().join("builder");
    let node = nvm(&home);
    let cache = home.join(".cache");
    let browsers = cache.join("ms-playwright");
    let prefix = playwright(&cache, &browsers);
    let mut daemon = DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[
            ("HOME", home.display().to_string()),
            ("NVM_DIR", home.join(".nvm").display().to_string()),
            ("XDG_CACHE_HOME", cache.display().to_string()),
            // Named, so one the test's own environment holds is not the daemon's.
            ("PLAYWRIGHT_BROWSERS_PATH", browsers.display().to_string()),
        ],
    );
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    let ceo: AgentId = client
        .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|p| p.ceo))
        .await
        .unwrap();
    client
        .send_chat(project, "PROBE", vec![], None)
        .await
        .unwrap();
    client
        .wait_for(WAIT, |s| {
            s.projects
                .get(&project)?
                .messages()
                .any(|m| m.message.body == "probed")
                .then_some(())
        })
        .await
        .expect("the chief probes its sandbox");

    let worktree =
        x100_store::Git::new(PathBuf::from(env.project_dir("fernleaf"))).worktree_path(ceo);
    let out = std::fs::read_to_string(worktree.join("probe.txt")).expect("the chief's probe");
    let has = |line: &str| out.lines().any(|l| l == line);
    assert!(has("PROBED"), "{out}");
    let shared = node.join("bin/node").display().to_string();
    assert!(
        has(&format!("NODE {shared}")),
        "the shared Node is first: {out}"
    );
    assert!(
        has("v40.0.0-standin"),
        "the newest long-term Node runs: {out}"
    );
    assert!(
        has(&format!("BROWSERS {}", browsers.display())),
        "pointed at the browsers: {out}"
    );
    assert!(
        has(&format!(
            "MODULES {}",
            prefix.join("lib/node_modules").display()
        )),
        "pointed at x100's Playwright: {out}"
    );
    assert!(has("NO-DOWNLOAD 1"), "{out}");
    assert!(
        has("SEES chromium-1248 chromium_headless_shell-1248"),
        "the browsers are shown: {out}"
    );
    assert!(
        out.contains(&format!("PACKAGE {{\"version\":\"{PLAYWRIGHT}\"}}")),
        "the package is shown: {out}"
    );

    let pack = client
        .request(ReadTranscript {
            project,
            agent: ceo,
            after: None,
            limit: 1000,
        })
        .await
        .unwrap()
        .entries
        .into_iter()
        .find_map(|e| match e.entry.item {
            Item::StartPack { text } => Some(text),
            _ => None,
        })
        .expect("the chief's start pack");
    assert!(
        pack.contains("Node 40.0.0 (with npm) is first on your PATH."),
        "{pack}"
    );
    assert!(
        pack.contains(&format!(
            "Playwright {PLAYWRIGHT} and its Chromium are installed"
        )) && pack.contains("Do not download browsers"),
        "{pack}"
    );
    daemon.terminate();
}
