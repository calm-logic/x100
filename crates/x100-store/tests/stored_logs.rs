//! Logs stored by earlier builds still read: every fixture under `tests/stored_logs/<build>/` is
//! put into a data directory as it was stored, opened as the daemon opens it, and must fold to
//! the facts the build that wrote it folded. Every stored row must also read into today's types
//! without losing a field. A missing default fails the open; a field dropped or read as something
//! else fails the row check; a default that changes what the log means fails the facts. See
//! `CONTRIBUTING.md` for adding a fixture.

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

#[test]
fn every_stored_log_from_an_earlier_build_folds_to_what_its_build_folded() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty(), "no fixtures under {FIXTURES}");
    let mut failed = Vec::new();
    for f in &fixtures {
        let name = f.strip_prefix(FIXTURES).unwrap().display().to_string();
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(f.join(fixture::FACTS)).unwrap())
                .unwrap();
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

/// The builds that wrote fixtures before tasks became a tree on 2026-11-17, whose tasks were a
/// flat list.
const FLAT: [&str; 7] = [
    "4cc6ad7", "6288e5d", "6d0837c", "6fe050a", "9edcaf5", "c2bf676", "f00d2b4",
];

#[test]
fn tasks_stored_before_the_tree_show_as_they_were_at_its_top() {
    let mut flat_tasks = 0;
    for f in fixtures() {
        let build = f.parent().unwrap().file_name().unwrap().to_str().unwrap();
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
            if FLAT.contains(&build) {
                for t in s.tasks() {
                    assert!(
                        t.task.parent.is_none() && t.task.serves.is_none(),
                        "{}: {} was stored flat",
                        f.display(),
                        t.task.title
                    );
                    flat_tasks += 1;
                }
            }
        }
    }
    assert!(flat_tasks > 0, "the flat fixtures hold tasks");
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
    // R6a's builds stored the first comments: in each, the builder's comment on a sketch it sent
    // with a message, which no task holds and which it then removed, so no work was steered.
    for build in ["20df3de", "077ba0f"] {
        let s = &seen[&format!("{build}/files")];
        assert!(
            s.get("steering_comment").is_none(),
            "{build}/files: a comment on an upload no task holds steers nothing: {s}"
        );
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

/// A wait for a driver that ran out and drivers that failed three times running are worked out
/// from events every build wrote, so a log is listed for them whichever build wrote it, from the
/// first build whose fixtures hold them on.
#[test]
fn a_wait_that_ran_out_and_drivers_that_kept_failing_are_listed_from_any_build() {
    use x100_core::fold::Key;
    let (mut ran_out, mut failed) = (Vec::new(), Vec::new());
    for f in fixtures() {
        let data = tempfile::tempdir().unwrap();
        fixture::restore(&f, data.path());
        let keys = fixture::ever_waiting(data.path());
        if keys.iter().any(|k| matches!(k, Key::WaitRanOut(_))) {
            ran_out.push(f.clone());
        }
        if keys.iter().any(|k| matches!(k, Key::DriversFailed(_))) {
            failed.push(f.clone());
        }
    }
    assert!(
        ran_out.iter().any(|f| f.ends_with("refused")),
        "a chief whose wait ran out is listed: {ran_out:?}"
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
