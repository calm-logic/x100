//! PRD-87, gap 3: a program is asked for its models only in a sandbox of its own. A stand-in
//! `claude` on the daemon's `PATH` answers the probe Claude Code answers, and names among its
//! models what it could see where it ran: the builder's home, another harness's login, its own
//! login, x100's data. It sees only its own login, laid out as a driver's is, and what it lists
//! reaches the harness list. No sandbox is left after a probe, one that hangs is ended, and where
//! no sandbox can be made no program is asked, even with `run_without_sandbox` on.

mod common;

use std::path::PathBuf;

use common::{DaemonProc, WAIT};
use x100_client::{Client, Options};
use x100_core::harness::HarnessKind;
use x100_proto::{RescanHarnesses, SetDaemonSetting};

/// A machine for one daemon: the builder's home with a file in it, a login for Claude Code and
/// one for Codex, x100's data, and a directory holding only the stand-in program. Not under
/// `/tmp`, which a sandbox gives a `/tmp` of its own.
struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new(standin: &str) -> Machine {
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let m = Machine { dir };
        for d in ["home", "claude-login", "codex-login", "standin"] {
            std::fs::create_dir_all(m.path(d)).unwrap();
        }
        std::fs::write(m.path("home/builders-file"), "the builder's\n").unwrap();
        std::fs::write(m.path("claude-login/.credentials.json"), "{}").unwrap();
        std::fs::write(m.path("codex-login/auth.json"), "{}").unwrap();
        // Not in a directory named `bin`, whose parent a sandbox would show whole.
        let program = m.path("standin/claude");
        std::fs::write(
            &program,
            standin.replace("%M%", &m.dir.path().display().to_string()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        m
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    /// The daemon on real harnesses, no fake one, with only the stand-in to find. Its own
    /// environment names the Codex login as `CODEX_HOME`, as a builder's shell may.
    fn daemon(&self, extra: &[(&str, String)]) -> DaemonProc {
        let text = |rel: &str| self.path(rel).display().to_string();
        let mut env = vec![
            (
                "PATH".to_owned(),
                format!("{}:/usr/local/bin:/usr/bin:/bin", text("standin")),
            ),
            ("HOME".to_owned(), text("home")),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
            ("X100_CLAUDE_LOGIN".to_owned(), text("claude-login")),
            ("X100_CODEX_LOGIN".to_owned(), text("codex-login")),
            ("CODEX_HOME".to_owned(), text("codex-login")),
            ("CLAUDE_CONFIG_DIR".to_owned(), text("claude-login")),
        ];
        env.extend(extra.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
        let args = vec![
            "--data-dir".into(),
            self.path("data").into(),
            "--projects-root".into(),
            self.path("projects").into(),
        ];
        DaemonProc::spawn_in(args, &env)
    }

    async fn client(&self) -> Client {
        let mut options = Options::new(self.path("data/x100d.sock"), "test");
        options.startup_timeout = WAIT;
        Client::connect(options).await.expect("the daemon answers")
    }

    /// The probe sandboxes left in the daemon's sandboxes' directory.
    fn probe_boxes(&self) -> Vec<String> {
        std::fs::read_dir(self.path("data/sb"))
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with("models-"))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// What a harness of `kind` offers, by model name.
fn models(client: &Client, kind: &HarnessKind) -> Vec<String> {
    client.with_state(|s| {
        s.daemon
            .harnesses()
            .filter(|h| &h.kind == kind)
            .flat_map(|h| h.models.iter().map(|m| m.model.0.clone()))
            .collect()
    })
}

/// Answers Claude Code's `initialize` control request with a model, and with one id for each
/// thing it looked for, saying whether it was there. `%M%` is the machine's directory.
const SEEING: &str = r#"#!/bin/sh
read request
seen() { if [ -e "$1" ]; then echo yes; else echo no; fi; }
set_() { if [ -n "$1" ]; then echo yes; else echo no; fi; }
b=$(seen "%M%/home/builders-file")
o=$(seen "%M%/codex-login/auth.json")
l=$(seen "$HOME/.claude/.credentials.json")
d=$(seen "%M%/data/x100d.sock")
c=$(set_ "$CODEX_HOME$CLAUDE_CONFIG_DIR")
printf '{"type":"control_response","response":{"subtype":"success","request_id":"x100_models","response":{"models":[{"value":"claude-haiku-5-5","supportedEffortLevels":["low"]},{"value":"seen-builders-home-%s"},{"value":"seen-other-login-%s"},{"value":"seen-own-login-%s"},{"value":"seen-x100-data-%s"},{"value":"given-builders-dirs-%s"}]}}}\n' "$b" "$o" "$l" "$d" "$c"
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_program_is_asked_for_its_models_in_a_sandbox_that_shows_only_its_own_login() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let m = Machine::new(SEEING);
    let _daemon = m.daemon(&[]);
    let client = m.client().await;
    // A rescan waits for any probe under way, then asks again and finds the harnesses again.
    client.request(RescanHarnesses {}).await.unwrap();
    let mut said = models(&client, &HarnessKind::ClaudeCodeTerminal);
    said.sort();
    assert_eq!(
        said,
        [
            "claude-haiku-5-5",
            "given-builders-dirs-no",
            "seen-builders-home-no",
            "seen-other-login-no",
            "seen-own-login-yes",
            "seen-x100-data-no",
        ],
        "what the probe saw where it ran"
    );
    // The harness on a key has the same list, from the same program.
    let mut keyed = models(&client, &HarnessKind::ClaudeCode);
    keyed.sort();
    assert_eq!(keyed, said);
    assert_eq!(
        m.probe_boxes(),
        Vec::<String>::new(),
        "a probe's sandbox is left"
    );
}

/// Answers nothing, ever, as a program stuck on a dead network would. Its `sleep` names a
/// number to be found by.
const HANGING: &str = "#!/bin/sh\nexec sleep 6061\n";

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_never_answers_is_ended_with_its_sandbox_and_the_list_stands() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let m = Machine::new(HANGING);
    let _daemon = m.daemon(&[]);
    let client = m.client().await;
    let started = std::time::Instant::now();
    client.request(RescanHarnesses {}).await.unwrap();
    // The start's probe, then the rescan's, each ended at the bound and its sandbox destroyed.
    assert!(
        started.elapsed() < 2 * x100_drivers::catalog::PROBE_TIMEOUT + WAIT,
        "{:?}",
        started.elapsed()
    );
    let mut said = models(&client, &HarnessKind::ClaudeCodeTerminal);
    said.sort();
    let mut known: Vec<String> = x100_drivers::claude::models()
        .into_iter()
        .map(|m| m.model.0)
        .collect();
    known.sort();
    assert_eq!(said, known, "the static list stands");
    assert_eq!(
        m.probe_boxes(),
        Vec::<String>::new(),
        "a probe's sandbox is left"
    );
    assert_eq!(sleeping(6061), Vec::<u32>::new(), "the stand-in still runs");
}

/// Processes whose command line is `sleep <n>`.
fn sleeping(n: u32) -> Vec<u32> {
    let wanted = format!("sleep\0{n}\0");
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|c| c.ends_with(wanted.as_bytes()))
        })
        .collect()
}

/// Leaves a file on the host when it runs at all, which it can only do outside a sandbox.
const MARKING: &str = "#!/bin/sh\ntouch \"%M%/asked\"\nexec sleep 1\n";

#[tokio::test(flavor = "multi_thread")]
async fn where_no_sandbox_can_be_made_no_program_is_asked_even_run_without_one() {
    let m = Machine::new(MARKING);
    // A helper that is not there: no sandbox can be made.
    let missing = m.path("no-such-helper").display().to_string();
    let _daemon = m.daemon(&[("X100_SANDBOX_HELPER", missing)]);
    let client = m.client().await;
    // With drivers allowed to run without one, the harnesses are found again, from the static
    // lists.
    client
        .request(SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::RunWithoutSandbox(true),
        })
        .await
        .unwrap();
    client.request(RescanHarnesses {}).await.unwrap();
    let mut said = models(&client, &HarnessKind::ClaudeCodeTerminal);
    said.sort();
    let mut known: Vec<String> = x100_drivers::claude::models()
        .into_iter()
        .map(|m| m.model.0)
        .collect();
    known.sort();
    assert_eq!(said, known, "the static list is used");
    assert!(
        !m.path("asked").exists(),
        "the program was run outside a sandbox"
    );
}

/// The real Claude Code, on a dummy login, answers its probe in the sandbox: its list is what the
/// cache keeps, so the program was asked and said something there.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_claude_code_is_asked_in_its_sandbox_and_its_list_is_kept() {
    let Some(program) = common::available::installed("claude") else {
        return;
    };
    if common::available::skip_without_sandbox() {
        return;
    }
    let m = Machine::new("");
    let link = m.path("standin/claude");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(program.canonicalize().unwrap(), &link).unwrap();
    let _daemon = m.daemon(&[]);
    let client = m.client().await;
    client.request(RescanHarnesses {}).await.unwrap();
    let cache: serde_json::Value =
        serde_json::from_slice(&std::fs::read(m.path("data/model-cache.json")).unwrap()).unwrap();
    let cached: Vec<String> = cache["entries"]["claude_code"]["models"]
        .as_array()
        .expect("Claude Code's list is cached")
        .iter()
        .map(|m| m["model"].as_str().unwrap().to_owned())
        .collect();
    assert!(!cached.is_empty());
    let mut said = models(&client, &HarnessKind::ClaudeCodeTerminal);
    said.sort();
    let mut cached = cached;
    cached.sort();
    assert_eq!(said, cached);
    assert_eq!(
        m.probe_boxes(),
        Vec::<String>::new(),
        "a probe's sandbox is left"
    );
}
