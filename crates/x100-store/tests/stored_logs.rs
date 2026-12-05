//! Logs stored by earlier builds still read: every fixture under `tests/stored_logs/<build>/` is
//! put into a data directory as it was stored, opened as the daemon opens it, and must fold to
//! the facts the build that wrote it folded. Every stored row must also read into today's types
//! without losing a field. A missing default fails the open; a field dropped or read as something
//! else fails the row check; a default that changes what the log means fails the facts. See
//! `CONTRIBUTING.md` for adding a fixture.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "stored_logs/fixture.rs"]
mod fixture;

use std::path::{Path, PathBuf};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stored_logs");

/// Each fixture: `<build>/<scenario>`, sorted.
fn fixtures() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for build in dirs(Path::new(FIXTURES)) {
        out.extend(dirs(&build));
    }
    out.sort();
    out
}

fn dirs(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect()
}

/// Defaults the owner changed after builds whose fixtures are kept: where in the facts, what
/// those builds folded, and what a log that never set it means now. Meaning the new value is the
/// point of the change, so a fixture that folded the old default is expected to fold the new one;
/// one that set any value still folds what it set. No kept fixture sets these.
const CHANGED_DEFAULTS: &[(&str, u64, u64)] = &[
    // Decided by the owner, 2026-11-30: keep a driver's context under half its window.
    ("/daemon/settings/retire_at_context", 70, 50),
    // Chosen with it, 2026-11-30: a warm driver compacts after an accepted task before it is
    // forced to.
    ("/daemon/settings/compact_at_context", 50, 40),
];

#[test]
fn every_stored_log_from_an_earlier_build_folds_to_what_its_build_folded() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty(), "no fixtures under {FIXTURES}");
    let mut failed = Vec::new();
    for f in &fixtures {
        let name = f.strip_prefix(FIXTURES).unwrap().display().to_string();
        let mut stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(f.join(fixture::FACTS)).unwrap())
                .unwrap();
        for (at, old, new) in CHANGED_DEFAULTS {
            if let Some(v) = stored.pointer_mut(at)
                && v.as_u64() == Some(*old)
            {
                *v = (*new).into();
            }
        }
        // A fixture that says nothing would pass whatever today's code reads.
        let projects = stored["projects"].as_object().map_or(0, |p| p.len());
        assert!(
            stored["daemon"]["events"].as_u64() > Some(0) && projects > 0,
            "{name} holds no project"
        );
        failed.extend(
            fixture::dropped(f)
                .into_iter()
                .map(|d| format!("{name}: {d}")),
        );
        let data = tempfile::tempdir().unwrap();
        fixture::restore(f, data.path());
        match fixture::facts(data.path()) {
            Err(e) => failed.push(format!("{name}: {e}")),
            Ok(found) => {
                let mut diff = Vec::new();
                fixture::differences(&stored, &found, "", &mut diff);
                failed.extend(diff.into_iter().map(|d| format!("{name}: {d}")));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} differences across {} fixtures, which do not read as their build read them:\n{}",
        failed.len(),
        fixtures.len(),
        failed.join("\n")
    );
}

/// A transcript written before threads were kept has no task, turn, parent or source on any
/// entry, and still reads: each driver of an agent is one historical thread holding every entry
/// the driver wrote, and the threads together hold every entry of the agent's transcript. A fold
/// check alone does not show it: the rows must be read through the thread reads.
#[test]
fn every_stored_transcript_reads_through_the_thread_reads_as_historical_threads() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    // Include a pre-thread recording after applying the same migration as a builder.
    let old =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/remove_trials_migration/6d48a983/trial");
    let migrated = tempfile::tempdir().unwrap();
    fixture::restore(&old, migrated.path());
    let migration =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/migrate-remove-trials.py");
    let output = std::process::Command::new(python)
        .arg("-I")
        .arg(migration)
        .arg(migrated.path())
        .arg(env!("CARGO_BIN_EXE_x100-fold-check"))
        .output()
        .expect("python3 runs the Trials migration");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let old_threads = fixture::thread_facts(migrated.path()).unwrap();
    assert!(
        old_threads
            .iter()
            .all(|t| t.sound && t.thread_rows == t.transcript_rows)
    );
    let (mut agents, mut historical) = (0, old_threads.iter().map(|t| t.historical).sum::<u64>());
    for f in fixtures() {
        let name = f.strip_prefix(FIXTURES).unwrap().display().to_string();
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        for t in fixture::thread_facts(data.path()).unwrap_or_else(|e| panic!("{name}: {e}")) {
            assert!(t.sound, "{name}: {} reads as threads unsoundly", t.agent);
            assert_eq!(
                t.thread_rows, t.transcript_rows,
                "{name}: {}: the threads hold every entry once",
                t.agent
            );
            if t.transcript_rows > 0 {
                agents += 1;
                historical += t.historical;
            }
        }
    }
    assert!(agents > 0, "no fixture holds a transcript");
    assert!(
        historical > 0,
        "a fixture from before threads reads as historical threads"
    );
}

#[test]
fn every_stored_task_is_in_the_tree() {
    for f in fixtures() {
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        for s in fixture::states(data.path()) {
            // Every task is shown: the tree from its roots reaches all of them.
            let mut shown = 0;
            let mut stack: Vec<_> = s.roots().iter().map(|t| t.task.id).collect();
            while let Some(t) = stack.pop() {
                shown += 1;
                assert!(s.rollup(t).is_some());
                stack.extend(s.subtasks(t).map(|c| c.task.id));
            }
            assert_eq!(
                shown,
                s.tasks().count(),
                "{}: a task is not in the tree",
                f.display()
            );
        }
    }
}

/// Signals are derived by the fold, so logs written before they existed have them: each earlier
/// build's logs give the signals their events make.
#[test]
fn logs_from_builds_before_signals_have_them_derived() {
    let mut seen: std::collections::BTreeMap<String, serde_json::Value> = Default::default();
    for f in fixtures() {
        let name = f.strip_prefix(FIXTURES).unwrap().display().to_string();
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        let found = fixture::facts(data.path()).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (_, p) in found["projects"].as_object().unwrap() {
            seen.insert(name.clone(), p["signals"].clone());
        }
    }
    let has = |scenario: &str, kind: &str| {
        seen.iter()
            .filter(|(name, _)| name.ends_with(&format!("/{scenario}")))
            .all(|(name, s)| {
                let n = s[kind].as_u64().unwrap_or(0);
                assert!(n > 0, "{name} makes no {kind} signal: {s}");
                true
            })
    };
    assert!(has("fernleaf", "accepted_first_time"));
    assert!(has("handoff", "handed_off"));
    assert!(has("objective", "score_rose"));
    assert!(has("high-risk", "denied"));
    // R2's second round stored a climb on a flat score with work sent back and a failed round.
    for kind in ["sent_back", "failed", "score_stalled"] {
        assert!(has("signals", kind));
    }
}

/// Logs from builds before ratings rate nothing: a project whose chief has had a driver has no
/// rating due, so its chief's next turn starts as it did then, with no tier floor. Their harnesses
/// read as mid tier until the daemon states its catalogue again. A fixture from a build with
/// ratings keeps the rating its build made.
#[test]
fn logs_from_builds_before_ratings_rate_nothing() {
    let mut rated = 0;
    for f in fixtures() {
        let name = f.strip_prefix(FIXTURES).unwrap().display().to_string();
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(f.join(fixture::FACTS)).unwrap())
                .unwrap();
        let before_ratings = stored["projects"]
            .as_object()
            .unwrap()
            .values()
            .all(|p| p.get("rating_due").is_none());
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        let found = fixture::facts(data.path()).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (id, p) in found["projects"].as_object().unwrap() {
            let chief = p["chief"].as_str().unwrap();
            let chief_drove = p["drivers"]
                .as_object()
                .unwrap()
                .values()
                .any(|d| d["agent"] == chief && d["purpose"] == "work");
            if before_ratings {
                assert!(p["chief_rating"].is_null(), "{name} {id}: rated");
                if chief_drove {
                    assert_eq!(p["rating_due"], false, "{name} {id}: a rating due");
                }
            } else if !p["chief_rating"].is_null() {
                rated += 1;
            }
        }
        if before_ratings {
            for (id, h) in found["daemon"]["harnesses"].as_object().unwrap() {
                let tiers = h["tiers"].as_array().unwrap();
                assert!(tiers.iter().all(|t| t == "mid"), "{name} {id}: {tiers:?}");
            }
        }
    }
    assert!(rated > 0, "no fixture holds a rating");
}

/// What waits for the builder is derived from the log, so a log an earlier build wrote shows its
/// waiting items too: every action it left held is in the list, and a chief that ran out of
/// reminders to answer the builder is; messages left unanswered before reminders existed are not.
#[test]
fn logs_from_earlier_builds_list_what_waits_in_them() {
    let (mut listed, mut unanswered) = (0, 0);
    for f in fixtures() {
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        for s in fixture::states(data.path()) {
            let waiting = s.waiting();
            for held in s.held_actions() {
                assert!(
                    waiting
                        .iter()
                        .any(|w| w.key() == x100_core::fold::Key::Action(held.action.id)),
                    "{}: held action {} is not listed",
                    f.display(),
                    held.action.id
                );
            }
            listed += waiting.len();
            let reminded = waiting
                .iter()
                .filter(|w| matches!(w.key(), x100_core::fold::Key::Unanswered(_)))
                .count();
            // Only the log of a chief that ran out of reminders, which no build before them wrote.
            assert!(
                reminded == 0 || f.ends_with("unanswered"),
                "{}: an old message is brought up",
                f.display()
            );
            unanswered += reminded;
        }
    }
    assert!(listed > 0, "the fixtures leave something waiting");
    assert!(unanswered > 0, "a chief out of reminders is listed");
}

/// A wait for a driver past its deadline and drivers that failed three times running are worked
/// out from events every build wrote, so a log is listed for them whichever build wrote it, from
/// the first build whose fixtures hold them on: a deadline's firing while the agent waits, and
/// the failures themselves.
#[test]
fn a_wait_past_its_deadline_and_drivers_that_kept_failing_are_listed_from_any_build() {
    use x100_core::fold::Key;
    let (mut late, mut failed) = (Vec::new(), Vec::new());
    for f in fixtures() {
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        let keys = fixture::ever_waiting(data.path());
        if keys.iter().any(|k| matches!(k, Key::WaitedTooLong(_))) {
            late.push(f.clone());
        }
        if keys.iter().any(|k| matches!(k, Key::DriversFailed(_))) {
            failed.push(f.clone());
        }
    }
    assert!(
        late.iter().any(|f| f.ends_with("refused")),
        "a chief whose wait passed its deadline is listed: {late:?}"
    );
    assert!(
        failed.iter().any(|f| f.ends_with("crashes")),
        "a chief whose drivers kept failing is listed: {failed:?}"
    );
}

/// Logs from builds before R3 have the history of their team derived: every lead that ever
/// joined is a step of a change in it, and the first change of a project with leads is the team
/// its chief formed. A fixture from R3's build holds a change the chief made by the setting and
/// the builder's revert of it.
#[test]
fn logs_from_builds_before_r3_have_their_teams_history_derived() {
    use x100_core::agent::Position;
    use x100_core::fold::ChangedBy;
    use x100_core::team::TeamStep;
    let (mut with_leads, mut by_chief, mut reverted) = (0, 0, 0);
    for f in fixtures() {
        let name = f.strip_prefix(FIXTURES).unwrap().display().to_string();
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        for p in fixture::states(data.path()) {
            let team = &p.project().unwrap().team;
            let leads: Vec<_> = team
                .members()
                .filter(|(_, pos)| matches!(pos, Position::Lead { .. }))
                .map(|(a, _)| a)
                .collect();
            let history = p.team_history();
            let joined: Vec<_> = history
                .iter()
                .flat_map(|c| &c.change.steps)
                .filter_map(|s| match s {
                    TeamStep::Join(a) => Some(a.id),
                    _ => None,
                })
                .collect();
            for lead in &leads {
                let promoted = history
                    .iter()
                    .flat_map(|c| &c.change.steps)
                    .any(|s| matches!(s, TeamStep::Promote { agent, .. } if agent == lead));
                assert!(
                    joined.contains(lead) || promoted,
                    "{name}: lead {lead} is in no change: {history:#?}"
                );
            }
            if !leads.is_empty() {
                with_leads += 1;
                assert_eq!(history[0].by, ChangedBy::Formed, "{name}: {history:#?}");
            }
            by_chief += history.iter().filter(|c| c.by == ChangedBy::Chief).count();
            reverted += history
                .iter()
                .filter(|c| c.by == ChangedBy::Reverted)
                .count();
        }
    }
    assert!(with_leads > 0, "no fixture has a team");
    assert!(by_chief > 0 && reverted > 0, "no fixture from R3's build");
}

/// Logs from builds before R7 merge as they did: their projects set neither which merges wait nor
/// a check, so merges wait as each project's "Ask me about" level said, and every merge they hold
/// folds as it did. A fixture from R7's build holds a run of the check and a comment on a line
/// naming the worker that wrote it, and one from its third round an approval of a change and a
/// merge made again with another, held for review again.
#[test]
fn logs_from_builds_before_r7_merge_as_they_did_and_r7s_hold_its_review() {
    use x100_core::comment::Said;
    use x100_core::review::MergeReview;
    let (mut checked, mut on_a_line, mut remade) = (0, 0, 0);
    for f in fixtures() {
        let name = f.strip_prefix(FIXTURES).unwrap().display().to_string();
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        for p in fixture::states(data.path()) {
            let settings = &p.project().unwrap().settings;
            if settings.review.merges.is_none() {
                assert_eq!(
                    settings.merge_review(),
                    MergeReview::of_level(settings.ask_me_about),
                    "{name}: an unset choice follows the level"
                );
            }
            for t in p.tasks() {
                for e in &t.thread {
                    match &e.said {
                        Said::Check(_) => checked += 1,
                        Said::Remade(_) => remade += 1,
                        Said::Comment(c) if c.at.as_ref().is_some_and(|l| l.writer.is_some()) => {
                            on_a_line += 1
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    assert!(checked > 0, "no fixture from R7's build holds a check");
    assert!(
        on_a_line > 0,
        "no fixture from R7's build holds a comment on a line"
    );
    assert!(
        remade > 0,
        "no fixture from R7's third round holds a merge made again"
    );
}

/// A log that holds a `wait` call with its optional `observe` reads back as it was written, and
/// folds to what the same log folds without it: the field is one a call leaves out when it is
/// not given, so every call stored before it reads as before.
#[test]
fn a_stored_wait_with_an_observed_subject_reads_back_whole_and_folds_alike() {
    use x100_core::action::Request;
    use x100_core::event::{Envelope, ProjectEvent};
    use x100_core::fold::ProjectState;
    use x100_core::testing::fernleaf;
    use x100_core::tool::{Subject, ToolCall};

    let mut log = fernleaf().log;
    let plain = ProjectState::fold(&log).expect("the scenario folds");
    let mut changed = 0;
    for e in &mut log {
        if let ProjectEvent::ActionProposed(a) = &mut e.event
            && let Request::Tool {
                call: ToolCall::Wait { task, observe, .. },
                ..
            } = &mut a.request
        {
            *observe = Some(Subject::Task(*task));
            changed += 1;
        }
    }
    assert!(changed > 0, "the scenario has a wait to carry it");
    let rows: Vec<String> = log
        .iter()
        .map(|e| serde_json::to_string(e).expect("a row"))
        .collect();
    assert!(rows.iter().any(|r| r.contains("\"observe\"")));
    let back: Vec<Envelope<ProjectEvent>> = rows
        .iter()
        .map(|r| serde_json::from_str(r).expect("a stored row reads"))
        .collect();
    assert_eq!(back, log, "no field is lost or changed");
    let folded = ProjectState::fold(&back).expect("it folds");
    assert_eq!(folded.seq(), plain.seq());
    assert_eq!(
        folded.tasks().map(|t| t.state.name()).collect::<Vec<_>>(),
        plain.tasks().map(|t| t.state.name()).collect::<Vec<_>>()
    );
    // A call without the field is written without it, so what was stored before reads as before.
    let plain_rows: Vec<String> = fernleaf()
        .log
        .iter()
        .map(|e| serde_json::to_string(e).unwrap())
        .collect();
    assert!(plain_rows.iter().all(|r| !r.contains("observe")));
}
