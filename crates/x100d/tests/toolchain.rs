mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::available::skip_without_sandbox;
use common::{DaemonProc, Env, WAIT, create_project};
use x100_core::id::AgentId;
use x100_core::thread::{InputKind, ItemBody as Item};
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
  {{ text = "probed" }},
]
"#
    )
}

fn executable(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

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

fn sandbox_browsers(env: &Env, seen: &Path) -> bool {
    let Ok(inside) = seen.strip_prefix(env.data.join("sb")) else {
        return false;
    };
    inside.components().count() == 3 && inside.ends_with("seatbelt/browsers")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_leads_sandbox_runs_the_shared_node_sees_the_shared_playwright_and_its_pack_says_so() {
    if skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), script()).unwrap();
    let home = env.dir.path().join("builder");
    let node = nvm(&home);
    let cache = match cfg!(target_os = "macos") {
        true => home.join("Library/Caches"),
        false => home.join(".cache"),
    };
    let browsers = cache.join("ms-playwright");
    let prefix = playwright(&cache, &browsers);
    let mut daemon = DaemonProc::spawn_adding(
        env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"))),
        &[
            ("HOME", home.display().to_string()),
            ("NVM_DIR", home.join(".nvm").display().to_string()),
            ("XDG_CACHE_HOME", cache.display().to_string()),
            ("PLAYWRIGHT_BROWSERS_PATH", browsers.display().to_string()),
        ],
    );
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    let lead: AgentId = client
        .wait_for(WAIT, |s| {
            s.projects.get(&project)?.project().map(|p| p.lead)
        })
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
        .expect("the project lead probes its sandbox");

    let worktree =
        x100_store::Git::new(PathBuf::from(env.project_dir("fernleaf"))).worktree_path(lead);
    let out =
        std::fs::read_to_string(worktree.join("probe.txt")).expect("the project lead's probe");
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
    let seen = PathBuf::from(
        out.lines()
            .find_map(|l| l.strip_prefix("BROWSERS "))
            .unwrap_or_default(),
    );
    let shown = match std::env::var("X100_SANDBOX").as_deref() {
        Ok("seatbelt") => sandbox_browsers(&env, &seen),
        _ => seen == browsers,
    };
    assert!(shown, "pointed at the browsers: {out}");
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

    let pack = x100_client::thread_view::read_agent_items(&client, project, lead)
        .await
        .unwrap()
        .into_iter()
        .find_map(|e| match e.body {
            Item::Input {
                kind: InputKind::StartPack,
                text,
                ..
            } => Some(text),
            _ => None,
        })
        .expect("the project lead's start pack");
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
