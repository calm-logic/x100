#![cfg(target_os = "macos")]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::ChildStdout;

use common::*;
use x100_sandbox::toolchain::{self, Toolchain};
use x100_sandbox::{Backend, Sandbox, Seatbelt};

struct Rig {
    sandbox: Sandbox,
    env: Vec<(String, String)>,
    work: PathBuf,
    program: PathBuf,
    base: tempfile::TempDir,
}

fn chain() -> Option<Toolchain> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let path = std::env::var_os("PATH");
    let nvm = toolchain::nvm_dir(home.as_deref());
    let Some(node) = toolchain::find_node(path.as_deref(), nvm.as_deref()) else {
        missing("node", "no Node of 18 or newer is installed");
        return None;
    };
    let browsers = toolchain::browsers_dir(home.as_deref())?;
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("x100-toolchain");
    let claim = std::fs::File::create(dir.with_extension("lock")).unwrap();
    claim.lock().unwrap();
    match toolchain::prepare_playwright(&dir, &node, &browsers) {
        Ok(playwright) => Some(Toolchain {
            node: Some(node),
            playwright: Some(playwright),
        }),
        Err(why) => {
            missing("browser", &format!("no Playwright could be made: {why}"));
            None
        }
    }
}

async fn rig(test: &str) -> Option<Rig> {
    let chain = chain()?;
    let base = scratch();
    let work = dir(base.path().join("work"));
    let mut spec = spec(test, base.path(), &work);
    spec.programs = chain.paths();
    let backend = Seatbelt {
        browsers: chain.playwright.as_ref().map(|p| p.browsers.clone()),
        ..seatbelt()
    };
    let sandbox = backend.create(spec).await.unwrap();
    let shown = sandbox.browsers().unwrap().to_path_buf();
    let mut env = base_env(&sandbox);
    env.extend(chain.env());
    env.retain(|(k, _)| k != "PATH" && k != "PLAYWRIGHT_BROWSERS_PATH");
    env.push((
        "PLAYWRIGHT_BROWSERS_PATH".into(),
        shown.display().to_string(),
    ));
    let mut path: Vec<String> = chain
        .path_front()
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    path.push("/usr/bin:/bin".into());
    env.push(("PATH".into(), path.join(":")));
    let program = find(&shown, "chrome-headless-shell").unwrap();
    Some(Rig {
        sandbox,
        env,
        work,
        program,
        base,
    })
}

fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let kind = e.file_type().ok()?;
        match kind.is_dir() {
            true => find(&e.path(), name),
            false => (e.file_name() == name).then(|| e.path()),
        }
    })
}

fn processes() -> Vec<(String, String)> {
    let out = std::process::Command::new("/bin/ps")
        .args(["-axo", "pgid=,command="])
        .output()
        .unwrap();
    stdout(&out)
        .lines()
        .filter_map(|l| l.trim().split_once(' '))
        .filter(|(_, command)| {
            let program = command.split_whitespace().next().unwrap_or_default();
            program.ends_with("/chrome-headless-shell")
        })
        .map(|(group, command)| (group.to_owned(), command.to_owned()))
        .collect()
}

async fn until<T>(what: &str, mut holds: impl FnMut() -> Option<T>) -> T {
    for _ in 0..200 {
        if let Some(found) = holds() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what}: {:?}", processes());
}

async fn ended(group: &str) {
    until("the browser and its helpers end", || {
        (!processes().iter().any(|(g, _)| g == group)).then_some(())
    })
    .await;
}

impl Rig {
    async fn run(&self, script: &str) -> std::process::Output {
        run_env(&self.sandbox, script, &self.env).await
    }

    fn browser(&self) -> Option<String> {
        let base = self.base.path().to_str().unwrap();
        let found = processes().into_iter().find(|(_, c)| c.contains(base));
        found.map(|(group, _)| group)
    }

    async fn started(&self) -> String {
        until("the browser starts with its helpers", || {
            let group = self.browser()?;
            let size = processes().iter().filter(|(g, _)| *g == group).count();
            (size > 1).then_some(group)
        })
        .await
    }

    fn start(&self) -> tokio::process::Child {
        let script = format!(
            "exec '{}' --user-data-dir=\"$TMPDIR/kept\" --remote-debugging-pipe about:blank \
             3<>\"$TMPDIR/in\" 4<>\"$TMPDIR/out\"",
            self.program.display()
        );
        for pipe in ["in", "out"] {
            let at = self.sandbox.tmp().join(pipe);
            nix::unistd::mkfifo(&at, nix::sys::stat::Mode::S_IRWXU).unwrap();
        }
        spawn(&self.sandbox, &script, &self.env)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn playwright_drives_the_browser_as_it_is() {
    let Some(rig) = rig("uses").await else { return };
    let uses = include_str!("browser_uses.js");
    std::fs::write(rig.work.join("uses.js"), uses).unwrap();
    let out = rig.run("node uses.js").await;
    assert!(out.status.success(), "{}", text(&out));
    until("a closed browser is gone", || {
        rig.browser().is_none().then_some(())
    })
    .await;
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn playwrights_own_test_runner_works_with_many_browsers_at_once() {
    let Some(rig) = rig("runner").await else {
        return;
    };
    let tests = "const { test, expect } = require('@playwright/test');\n\
        for (let i = 0; i < 24; i++) test(`t${i}`, async ({ page }) => {\n\
          await page.setContent(`<h1>${i}</h1>`);\n\
          await expect(page.locator('h1')).toHaveText(String(i));\n\
        });\n";
    std::fs::write(rig.work.join("many.spec.js"), tests).unwrap();
    let config = "module.exports = { workers: 4, fullyParallel: true, retries: 0 };";
    std::fs::write(rig.work.join("playwright.config.js"), config).unwrap();
    let out = rig.run("playwright test --reporter=line").await;
    assert!(stdout(&out).contains("24 passed"), "{}", text(&out));
    rig.sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_browser_ends_with_its_stand_in_and_with_the_sandbox() {
    let Some(rig) = rig("ends").await else { return };
    let mut started = rig.start();
    let group = rig.started().await;
    started.start_kill().unwrap();
    let _ = started.wait().await;
    ended(&group).await;

    for pipe in ["in", "out"] {
        std::fs::remove_file(rig.sandbox.tmp().join(pipe)).unwrap();
    }
    let _started = rig.start();
    let group = rig.started().await;
    rig.sandbox.destroy().await.unwrap();
    assert!(!processes().iter().any(|(g, _)| *g == group));
}

const LAUNCHD_NAMES: &[&str] = &[
    "com.apple.system.notification_center",
    "com.apple.CoreServices.coreservicesd",
    "com.apple.SecurityServer",
];

fn probe_installed(base: &Path) -> PathBuf {
    let installed = base.join("ms-playwright");
    let build = dir(installed.join("chromium_headless_shell-1/chrome-headless-shell-mac-arm64"));
    let source = base.join("ports_probe.c");
    std::fs::write(&source, include_str!("ports_probe.c")).unwrap();
    let built = std::process::Command::new("cc")
        .arg("-o")
        .arg(build.join("chrome-headless-shell"))
        .arg(&source)
        .status()
        .unwrap();
    assert!(built.success());
    installed
}

async fn probed(test: &str, base: &Path, installed: &Path) -> (Sandbox, String) {
    let work = dir(base.join(format!("work-{test}")));
    let mut spec = spec(test, base, &work);
    spec.programs = vec![installed.to_path_buf()];
    let backend = Seatbelt {
        browsers: Some(installed.to_path_buf()),
        ..seatbelt()
    };
    let sandbox = backend.create(spec).await.unwrap();
    let stand_in = find(sandbox.browsers().unwrap(), "chrome-headless-shell").unwrap();
    (sandbox, format!("'{}'", stand_in.display()))
}

async fn line(lines: &mut Lines<BufReader<ChildStdout>>) -> String {
    tokio::time::timeout(Duration::from_secs(30), lines.next_line())
        .await
        .expect("the probe speaks in time")
        .unwrap()
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sandbox_with_a_browser_still_cannot_reach_launchd() {
    let base = scratch();
    let installed = probe_installed(base.path());
    let program = find(&installed, "chrome-headless-shell").unwrap();
    let host = std::process::Command::new(&program)
        .arg("launchd")
        .args(LAUNCHD_NAMES)
        .output()
        .unwrap();
    for name in LAUNCHD_NAMES {
        assert!(
            stdout(&host).contains(&format!("{name} found")),
            "{}",
            text(&host)
        );
    }
    let (sandbox, stand_in) = probed("launchd", base.path(), &installed).await;
    let served = run(&sandbox, &format!("{stand_in} serve </dev/null")).await;
    assert!(stdout(&served).ends_with("met"), "{}", text(&served));
    let names = LAUNCHD_NAMES.join(" ");
    let asked = run(&sandbox, &format!("{stand_in} launchd {names}")).await;
    assert!(
        stdout(&asked).starts_with("bootstrap none"),
        "{}",
        text(&asked)
    );
    for name in LAUNCHD_NAMES {
        assert!(
            stdout(&asked).contains(&format!("{name} refused")),
            "{}",
            text(&asked)
        );
    }
    sandbox.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_sandboxs_browser_cannot_meet_the_first_ones_rendezvous_port() {
    let base = scratch();
    let installed = probe_installed(base.path());
    let (first, first_stand_in) = probed("first", base.path(), &installed).await;
    let (second, second_stand_in) = probed("second", base.path(), &installed).await;
    let mut serving = spawn(
        &first,
        &format!("sleep 60 | {first_stand_in} serve"),
        &base_env(&first),
    );
    let mut lines = BufReader::new(serving.stdout.take().unwrap()).lines();
    let said = line(&mut lines).await;
    let pid = said.strip_prefix("serving ").expect(&said).to_owned();
    assert_eq!(line(&mut lines).await, "sent 0");
    assert_eq!(line(&mut lines).await, "met");
    let met = run(&second, &format!("{second_stand_in} meet {pid}")).await;
    assert!(stdout(&met).starts_with("unknown"), "{}", text(&met));
    let again = run(&first, &format!("{first_stand_in} meet {pid}")).await;
    assert!(stdout(&again).starts_with("unknown"), "{}", text(&again));
    first.destroy().await.unwrap();
    second.destroy().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sandbox_is_made_before_its_browsers_are_installed() {
    let base = scratch();
    let work = dir(base.path().join("work"));
    let backend = Seatbelt {
        browsers: Some(base.path().join("ms-playwright")),
        ..seatbelt()
    };
    let sandbox = backend
        .create(spec("uninstalled", base.path(), &work))
        .await
        .unwrap();
    assert_eq!(sandbox.browsers(), None);
    let out = run(&sandbox, "echo made").await;
    assert_eq!(stdout(&out).trim(), "made", "{}", text(&out));
    sandbox.destroy().await.unwrap();
}
