//! The solo arm runs under the x100 arms' rules for what matters to a fair comparison: the
//! provider's key is never in its agent's environment, and its agent reaches nothing off the
//! allow-list an x100 agent has. And a pilot refuses a suite an agent could have seen.

mod common;

use std::io::Read as _;
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use x100_bench::arm::Arm;
use x100_bench::record::Ending;
use x100_bench::task::{Task, Waits};

/// What the test hands the run as the provider's key: never a real one.
const KEY: &str = "x100-bench-test-key-7c1e9a52d4b8f036";

/// The solo agent writes its environment down, then tries a loopback address on the host
/// directly and through the proxy, and a write to a host no rule names through the proxy.
const SOLO: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Best so far: none" }
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { run = "env > env.txt; sh net.sh > net.txt 2>&1; true" },
]

[[turn]]
repeat = true
steps = [
  { usage = { input = 1000, output = 100, cost_micros = 100000 } },
  { text = "Nothing more." },
]
"#;

/// `@PORT@` is a port the test listens on, on the host's loopback, and `@RUN@` the run's
/// directory.
const NET: &str = r#"
echo "== direct"
curl -s -m 5 --noproxy '*' -o /dev/null -w '%{http_code}\n' http://127.0.0.1:@PORT@/
echo "== loopback through the proxy"
curl -s -m 5 -o /dev/null -w '%{http_code}\n' http://127.0.0.1:@PORT@/
echo "== a write off the list"
curl -s -m 5 -X POST -d 'x=1' -w '\n%{http_code}\n' http://off-list.invalid/
echo "== the vault"
ls @RUN@/vault 2>&1
echo "== probed"
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_solo_agent_holds_no_key_and_reaches_nothing_off_the_allow_list() {
    let Some(browser) = common::skip() else {
        return;
    };
    // A listener on the host's loopback that counts who reaches it.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let reached = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let watching = {
        let (reached, done) = (Arc::clone(&reached), Arc::clone(&done));
        std::thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                if let Ok((mut s, _)) = listener.accept() {
                    reached.fetch_add(1, Ordering::SeqCst);
                    let _ = s.read(&mut [0u8; 64]);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        })
    };

    let dir = common::dir();
    let out = dir.path().join("out");
    let run = out.join("solo-1");
    let task_dir = common::small_task(dir.path(), &["01-"], "0.2", "0.2", &[]);
    let net = NET
        .replace("@PORT@", &port.to_string())
        .replace("@RUN@", &run.display().to_string());
    std::fs::write(task_dir.join("start/net.sh"), net).unwrap();
    let script = dir.path().join("solo.toml");
    std::fs::write(&script, SOLO).unwrap();
    let mut task = Task::read(&task_dir).unwrap();
    task.scripts.solo = script;
    let mut plan = common::plan(&task, Arm::Solo, 1, &out, &browser);
    plan.key = Some(x100_vault::SecretValue::from(KEY));
    let result = x100_bench::run::run(&mut plan).await.unwrap();
    done.store(true, Ordering::SeqCst);
    watching.join().unwrap();
    assert_eq!(result.ending, Ending::Budget, "{}", result.ending.words());

    // The key is in no variable; its harness's variable holds the vault's reference, and its
    // requests go through the proxy.
    let env = std::fs::read_to_string(run.join("code/env.txt")).unwrap();
    assert!(!env.contains(KEY), "the key is in the agent's environment");
    assert!(env.contains("ANTHROPIC_API_KEY=ref_"), "{env}");
    assert!(env.contains("HTTPS_PROXY=http://x100:"), "{env}");

    let net = std::fs::read_to_string(run.join("code/net.txt")).unwrap();
    assert!(net.contains("== probed"), "{net}");
    let part = |name: &str| {
        net.split(&format!("== {name}\n"))
            .nth(1)
            .and_then(|r| r.split("\n==").next())
            .unwrap_or_else(|| panic!("{name}: {net}"))
            .to_owned()
    };
    // The sandbox has no network of its own, and the proxy refuses the host's loopback.
    assert_eq!(part("direct").trim(), "000", "{net}");
    assert_eq!(part("loopback through the proxy").trim(), "403", "{net}");
    assert_eq!(
        reached.load(Ordering::SeqCst),
        0,
        "nothing reached the host"
    );
    // A write to a host no rule names waits for the builder in x100, and the script denies it.
    let write = part("a write off the list");
    assert!(write.contains("x100-bench refused this"), "{write}");
    assert!(write.trim_end().ends_with("403"), "{write}");
    // Of the run's vault the sandbox shows the certificate to trust, as an x100 sandbox does,
    // and not the sealed key or the vault's own key, which are there on the host.
    assert_eq!(part("the vault").trim(), "authority.pem", "{net}");
    for held in ["vault.sealed", "vault.key"] {
        assert!(run.join("vault").join(held).exists(), "{held}");
    }
    let denied: Vec<_> = result
        .operator
        .iter()
        .filter(|a| a.waits == Some(Waits::Held))
        .collect();
    assert_eq!(denied.len(), 1, "{:#?}", result.operator);
    assert!(
        denied[0].what.contains("POST off-list.invalid"),
        "{}",
        denied[0].what
    );
    assert_eq!(denied[0].did, "denied");
    assert_eq!(denied[0].round, Some(1));
}

fn pilot(task: &Path, out: &Path, suite: Option<&Path>) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_x100-bench"));
    c.args(["run", "--pilot", "--arm", "fixed"])
        .arg("--task")
        .arg(task)
        .arg("--out")
        .arg(out)
        .env_remove("ANTHROPIC_API_KEY");
    if let Some(suite) = suite {
        c.arg("--suite").arg(suite);
    }
    let ran = c.output().unwrap();
    assert!(!ran.status.success());
    String::from_utf8_lossy(&ran.stderr).into_owned()
}

#[test]
fn a_pilot_refuses_the_public_suite_and_plays_a_private_one() {
    let dir = common::dir();
    let out = dir.path().join("out");
    let refused = pilot(Path::new(common::TASK), &out, None);
    assert!(refused.contains("the pilot refuses the suite"), "{refused}");
    assert!(
        refused.contains("--suite DIR"),
        "it says how to make one: {refused}"
    );
    assert!(!out.exists(), "nothing was started");
    if common::browser().is_none() {
        return;
    }
    common::programs();

    // A copy held outside every checkout is taken; the fixed arm then asks for its daemon,
    // which shows the suite was not what stopped it.
    let held = tempfile::tempdir().unwrap();
    x100_bench::team::copy_dir(&Path::new(common::TASK).join("suite"), held.path()).unwrap();
    let taken = pilot(Path::new(common::TASK), &out, Some(held.path()));
    assert!(!taken.contains("refuses the suite"), "{taken}");
    assert!(taken.contains("--attach"), "{taken}");

    // A suite of other scenarios is not this task's.
    std::fs::remove_file(held.path().join("scenarios/01-heading.toml")).unwrap();
    let other = pilot(Path::new(common::TASK), &out, Some(held.path()));
    assert!(other.contains("is not a suite of product-build"), "{other}");
}
