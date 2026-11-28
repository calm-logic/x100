//! Configured harnesses in Settings: one item per configured harness x account (not per model),
//! clicking `+` connects multiple distinct provider accounts (Claude Code, Codex, Antigravity)
//! with their own auth method (local login directory or vault API key), and Remove disconnects
//! them.

mod common;

use common::*;
use x100_app::platform::FileDialog;
use x100_app::settings::SettingsView;
use x100_app::tabs::Tab;
use x100_core::capacity::Account;
use x100_core::harness::HarnessKind;

/// Invented for this test; it opens nothing anywhere.
const KEY: &str = "sk-ant-app-test-not-a-real-key-99b1";

#[test]
fn connecting_multiple_distinct_provider_accounts_shows_one_row_per_account() {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    run.rt
        .block_on(client.send_chat(project, "hi", vec![], None))
        .expect("the first message is sent");
    run.settle(&client, project);

    let logins = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let work_dir = logins.path().join("claude-work");
    let max_dir = logins.path().join("claude-max-2");
    std::fs::create_dir_all(&work_dir).unwrap();
    std::fs::create_dir_all(&max_dir).unwrap();

    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Settings").is_some()
    });
    click(&mut vcx, "tab-Settings");
    let main = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });
    let settings = vcx
        .read(|cx| main.read(cx).tab_view::<SettingsView>(Tab::Settings))
        .expect("the Settings tab");
    let before = vcx
        .read(|cx| settings.read(cx).shown().map(|m| m.harnesses.len()))
        .unwrap_or(0);
    assert!(before >= 1, "scripted harness is shown");

    // Connect two distinct Claude Code local login accounts via the `+` form's folder picker.
    run.cx.update(|cx| cx.set_global(FileDialog::System));
    for (label, dir) in [("Work Max", &work_dir), ("Personal Pro", &max_dir)] {
        click(&mut vcx, "harness-add-open");
        click(&mut vcx, "connect-label");
        vcx.simulate_input(label);
        click(&mut vcx, "connect-login-dir");
        assert!(run.cx.did_prompt_for_paths());
        run.cx.simulate_path_prompt_response({
            let dir = dir.clone();
            move |_| Some(vec![dir])
        });
        pump(&mut vcx);
        click(&mut vcx, "connect-submit");
        let want_label = format!("Claude Code \u{b7} {label}");
        pump_until(&mut vcx, "the connected account appears once", |vcx| {
            vcx.read(|cx| {
                settings.read(cx).shown().is_some_and(|m| {
                    m.harnesses.iter().filter(|h| h.label == want_label).count() == 1
                })
            })
        });
    }

    // Connect a third Claude Code account using an API key instead of a login directory.
    click(&mut vcx, "harness-add-open");
    click(&mut vcx, "connect-auth");
    click(&mut vcx, "connect-auth-1");
    click(&mut vcx, "connect-label");
    vcx.simulate_input("Team API");
    click(&mut vcx, "connect-api-key");
    vcx.simulate_input(KEY);
    click(&mut vcx, "connect-submit");
    pump_until(&mut vcx, "the API-key account appears once", |vcx| {
        vcx.read(|cx| {
            settings.read(cx).shown().is_some_and(|m| {
                m.harnesses
                    .iter()
                    .filter(|h| h.label == "Claude Code \u{b7} Team API")
                    .count()
                    == 1
            })
        })
    });

    // Verify all three connected accounts exist with distinct handover Account identities,
    // and the secret value never appears in state.
    let shown = vcx.read(|cx| settings.read(cx).shown().cloned().unwrap());
    assert_eq!(shown.harnesses.len(), before + 3);
    let daemon = client.state().daemon;
    assert!(!format!("{daemon:?}").contains(KEY));
    let work_id = shown
        .harnesses
        .iter()
        .find(|h| h.label == "Claude Code \u{b7} Work Max")
        .unwrap()
        .id;
    let personal_id = shown
        .harnesses
        .iter()
        .find(|h| h.label == "Claude Code \u{b7} Personal Pro")
        .unwrap()
        .id;
    let api_id = shown
        .harnesses
        .iter()
        .find(|h| h.label == "Claude Code \u{b7} Team API")
        .unwrap()
        .id;
    let work_h = daemon.harness(work_id).unwrap();
    let personal_h = daemon.harness(personal_id).unwrap();
    let api_h = daemon.harness(api_id).unwrap();
    assert_eq!(work_h.kind, HarnessKind::ClaudeCodeTerminal);
    assert_eq!(personal_h.kind, HarnessKind::ClaudeCodeTerminal);
    assert_eq!(api_h.kind, HarnessKind::ClaudeCode);
    assert_ne!(Account::of(work_h), Account::of(personal_h));
    assert_ne!(Account::of(work_h), Account::of(api_h));
    let cred_ref = api_h.credential.expect("bound vault credential");

    // Removing the API-key account disconnects it and removes its vault credential.
    let api_idx = shown.harnesses.iter().position(|h| h.id == api_id).unwrap();
    let remove_sel: &'static str =
        Box::leak(format!("harness-disconnect-{api_idx}").into_boxed_str());
    click(&mut vcx, remove_sel);
    pump_until(
        &mut vcx,
        "the disconnected account leaves the list",
        |vcx| {
            vcx.read(|cx| {
                settings
                    .read(cx)
                    .shown()
                    .is_some_and(|m| m.harnesses.iter().all(|h| h.id != api_id))
            })
        },
    );
    let cred_gone = client.with_state(|s| {
        s.daemon
            .credentials()
            .all(|c| c.credential.reference != cred_ref)
    });
    assert!(cred_gone, "disconnecting removes its vault key");
}
