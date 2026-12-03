//! The toolchain every sandbox is given, on this machine's real Node and Playwright: a command
//! in a sandbox with no network, in a folder with no `node_modules`, runs the Node it is given,
//! requires x100's Playwright, launches its Chromium and reads a page, and `npx playwright` runs
//! the same version, with nothing downloaded. Before this a sandbox's `node` was whichever came
//! first on the daemon's `PATH`, and every agent that tested a page installed a browser.
//!
//! Needs bubblewrap, a Node of 18 or newer and a Playwright with its Chromium: the daemon's own
//! preparation is run first into the build's folder, which fetches the package from npm, and the
//! browsers only where the builder's Playwright cache lacks them. A machine that cannot have them
//! fails here naming them, unless `X100_SKIP` names `node` or `browser`.

mod common;

use common::{base_env, bubblewrap, run_env, scratch, spec, text, unusable};
use x100_sandbox::Backend;
use x100_sandbox::toolchain::{self, PLAYWRIGHT, Toolchain};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sandboxed_command_runs_the_shared_node_and_launches_the_shared_chromium_offline() {
    if unusable("bubblewrap", common::bubblewrap_works()) {
        return;
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let path = std::env::var_os("PATH");
    let Some(node) = toolchain::find_node(
        path.as_deref(),
        toolchain::nvm_dir(home.as_deref()).as_deref(),
    ) else {
        common::missing("node", "no Node of 18 or newer is installed");
        return;
    };
    let Some(browsers) = toolchain::browsers_dir(home.as_deref()) else {
        common::missing("browser", "no home, so no Playwright cache");
        return;
    };
    // Kept across runs in the build's folder, so a second run fetches nothing.
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("x100-toolchain");
    let playwright = match toolchain::prepare_playwright(&dir, &node, &browsers) {
        Ok(p) => p,
        Err(why) => {
            common::missing(
                "browser",
                &format!("x100's Playwright could not be made: {why}"),
            );
            return;
        }
    };
    let chain = Toolchain {
        node: Some(node.clone()),
        playwright: Some(playwright),
    };

    let base = scratch();
    let work = common::dir(base.path().join("work"));
    let mut s = spec("toolchain", base.path(), &work);
    s.programs = chain.paths();
    let sandbox = bubblewrap().create(s).await.expect("a sandbox");
    let mut env = base_env(&sandbox);
    let mut path: Vec<String> = chain
        .path_front()
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    path.push("/usr/bin:/bin".into());
    env.retain(|(k, _)| k != "PATH");
    env.push(("PATH".into(), path.join(":")));
    env.extend(chain.env());

    let script = r#"
node --version
node -e "
const pw = require('playwright');
console.log('package', require('playwright/package.json').version);
(async () => {
  const b = await pw.chromium.launch();
  const p = await b.newPage();
  await p.setContent('<title>made inside</title>');
  console.log('title', await p.title());
  await b.close();
})().catch(e => { console.error('launch failed', e); process.exit(1); });
"
npx --offline playwright --version
ls node_modules 2>&1 | head -1
"#;
    let out = run_env(&sandbox, script, &env).await;
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains(&format!("v{}", node.version_text())),
        "the shared Node runs: {said}"
    );
    assert!(
        stdout.contains(&format!("package {PLAYWRIGHT}")),
        "x100's Playwright is required from a folder with none: {said}"
    );
    assert!(
        stdout.contains("title made inside"),
        "Chromium launches with no network: {said}"
    );
    assert!(
        stdout.contains(&format!("Version {PLAYWRIGHT}")),
        "npx runs the same Playwright: {said}"
    );
    assert!(
        stdout.contains("No such file"),
        "nothing was installed into the folder: {said}"
    );
    sandbox.destroy().await.expect("destroyed");
}
