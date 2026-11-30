//! The scratchpad tools' plans: what the folded state alone decides, and the state their events
//! fold to, on the scene's fake clock.

use std::time::Duration;

use x100_core::event::ProjectEvent;
use x100_core::memory::NoteName;
use x100_core::scratchpad::{SCRATCH_ENTRIES, SCRATCH_ENTRY_CHARS, SCRATCH_TTL_DEFAULT, ScratchId};
use x100_core::time::Clock;
use x100_core::tool::ToolCall;

use super::{Scene, scene};
use crate::tools::MemoryPlan;

fn write(text: &str, ttl_hours: Option<u32>) -> ToolCall {
    ToolCall::ScratchWrite {
        text: text.into(),
        ttl_hours,
    }
}

fn texts(s: &Scene, agent: x100_core::id::AgentId) -> Vec<(u32, String)> {
    let now = s.clock.now();
    s.state
        .agent(agent)
        .unwrap()
        .scratchpad
        .live(now)
        .map(|e| (e.id.0, e.text.clone()))
        .collect()
}

#[test]
fn a_write_is_recorded_for_the_writer_and_the_reply_names_the_entry_and_its_expiry() {
    let mut s = scene();
    let backend = s.f.backend;
    let plan = s
        .call(backend, &write("`make ship` needs the VPN", None))
        .expect("any agent writes its scratchpad");
    let expires = s.clock.now() + SCRATCH_TTL_DEFAULT;
    assert_eq!(
        plan.events,
        [(
            x100_core::party::Actor::Agent(backend),
            ProjectEvent::ScratchWritten {
                agent: backend,
                entry: ScratchId(1),
                text: "`make ship` needs the VPN".into(),
                expires: Some(expires),
            }
        )]
    );
    // Parsed: the order of an object's keys is not part of the reply.
    let reply: serde_json::Value = serde_json::from_str(plan.reply.as_deref().unwrap()).unwrap();
    assert_eq!(
        reply,
        serde_json::json!({
            "entry": 1,
            "expires": expires.as_millis(),
            "dropped": { "expired": [], "evicted": [] },
            "bounds": { "entries": 24, "entry_chars": 1000, "total_chars": 8000 },
        })
    );
    let notes_before = s.state.agent(backend).unwrap().memories.clone();
    s.state = s.folds(backend, &write("`make ship` needs the VPN", None));
    assert_eq!(
        texts(&s, backend),
        [(1, "`make ship` needs the VPN".into())]
    );
    // The scratchpad is the writer's own: nobody else's record changed.
    assert!(texts(&s, s.f.frontend).is_empty());
    assert_eq!(s.state.agent(backend).unwrap().memories, notes_before);
}

#[test]
fn a_write_the_bounds_rule_out_is_refused_with_the_bound() {
    let s = scene();
    let long = "x".repeat(SCRATCH_ENTRY_CHARS + 1);
    let refused = s.refused(s.f.backend, &write(&long, None));
    assert!(
        refused.contains("1001 characters, over the 1000"),
        "{refused}"
    );
    assert!(
        s.refused(s.f.backend, &write("  ", None))
            .contains("the entry is empty")
    );
    for hours in [0, 721] {
        let refused = s.refused(s.f.backend, &write("x", Some(hours)));
        assert!(
            refused.contains(&format!("`ttl_hours` is from 1 to 720, not {hours}")),
            "{refused}"
        );
    }
    assert!(s.call(s.f.backend, &write("x", Some(720))).is_ok());
}

#[test]
fn entries_expire_on_the_clock_and_the_next_write_drops_them() {
    let mut s = scene();
    let backend = s.f.backend;
    s.state = s.folds(backend, &write("short lived", Some(1)));
    s.state = s.folds(backend, &write("lasts a week", None));
    assert_eq!(texts(&s, backend).len(), 2);

    s.clock
        .advance(Duration::from_secs(3600) - Duration::from_millis(1));
    assert_eq!(texts(&s, backend).len(), 2, "a millisecond before its time");
    s.clock.advance(Duration::from_millis(1));
    assert_eq!(texts(&s, backend), [(2, "lasts a week".into())]);
    // Held until a write makes room, and not updatable meanwhile.
    assert_eq!(
        s.state.agent(backend).unwrap().scratchpad.entries().len(),
        2
    );
    let update = ToolCall::ScratchUpdate {
        entry: ScratchId(1),
        text: Some("too late".into()),
        ttl_hours: None,
    };
    assert!(
        s.refused(backend, &update)
            .contains("there is no entry 1 in your scratchpad, or it has expired")
    );

    let plan = s.call(backend, &write("next", None)).unwrap();
    assert!(
        plan.reply.unwrap().contains("\"expired\":[1]"),
        "the reply says what expired"
    );
    s.state = s.folds(backend, &write("next", None));
    assert_eq!(
        s.state
            .agent(backend)
            .unwrap()
            .scratchpad
            .entries()
            .iter()
            .map(|e| e.id.0)
            .collect::<Vec<_>>(),
        [2, 3]
    );

    s.clock.advance(SCRATCH_TTL_DEFAULT);
    assert!(texts(&s, backend).is_empty());
}

#[test]
fn the_entry_after_the_last_fitting_one_drops_the_one_touched_longest_ago() {
    let mut s = scene();
    let backend = s.f.backend;
    for i in 1..=SCRATCH_ENTRIES {
        s.state = s.folds(backend, &write(&format!("fact {i}"), None));
    }
    assert_eq!(texts(&s, backend).len(), SCRATCH_ENTRIES);
    let update = ToolCall::ScratchUpdate {
        entry: ScratchId(1),
        text: Some("fact 1, revised".into()),
        ttl_hours: None,
    };
    s.state = s.folds(backend, &update);
    let plan = s.call(backend, &write("fact 25", None)).unwrap();
    assert!(plan.reply.unwrap().contains("\"evicted\":[2]"));
    s.state = s.folds(backend, &write("fact 25", None));
    let held = texts(&s, backend);
    assert_eq!(held.len(), SCRATCH_ENTRIES);
    assert_eq!(held[0], (3, "fact 3".into()), "entry 2 went, not entry 1");
    assert_eq!(held[SCRATCH_ENTRIES - 2], (1, "fact 1, revised".into()));
    assert_eq!(held[SCRATCH_ENTRIES - 1], (25, "fact 25".into()));
}

#[test]
fn an_update_changes_text_or_time_and_needs_one_of_them() {
    let mut s = scene();
    let backend = s.f.backend;
    s.state = s.folds(backend, &write("old", Some(2)));
    let nothing = ToolCall::ScratchUpdate {
        entry: ScratchId(1),
        text: None,
        ttl_hours: None,
    };
    assert!(
        s.refused(backend, &nothing)
            .contains("`text`, a new `ttl_hours`, or both")
    );
    s.clock.advance(Duration::from_secs(3600));
    let longer = ToolCall::ScratchUpdate {
        entry: ScratchId(1),
        text: None,
        ttl_hours: Some(10),
    };
    s.state = s.folds(backend, &longer);
    let entry = s
        .state
        .agent(backend)
        .unwrap()
        .scratchpad
        .entry(ScratchId(1))
        .unwrap()
        .clone();
    assert_eq!(entry.text, "old", "the text was kept");
    assert_eq!(
        entry.expires,
        Some(s.clock.now() + Duration::from_secs(10 * 3600))
    );
    let retext = ToolCall::ScratchUpdate {
        entry: ScratchId(1),
        text: Some("new".into()),
        ttl_hours: None,
    };
    s.state = s.folds(backend, &retext);
    let entry = s
        .state
        .agent(backend)
        .unwrap()
        .scratchpad
        .entry(ScratchId(1))
        .unwrap();
    assert_eq!(entry.text, "new");
    assert_eq!(
        entry.expires,
        Some(s.clock.now() + Duration::from_secs(10 * 3600)),
        "the time was kept"
    );
}

#[test]
fn an_agent_prunes_its_own_and_a_manager_its_direct_reports() {
    let mut s = scene();
    let (backend, tech, frontend) = (s.f.backend, s.f.tech, s.f.frontend);
    for text in ["a", "b", "c"] {
        s.state = s.folds(backend, &write(text, None));
    }
    let prune = |entries: &[u32], agent| ToolCall::ScratchPrune {
        entries: entries.iter().map(|e| ScratchId(*e)).collect(),
        agent,
    };
    s.state = s.folds(backend, &prune(&[2], None));
    assert_eq!(texts(&s, backend), [(1, "a".into()), (3, "c".into())]);
    // A lead prunes its report's; a peer does not; nothing is pruned when one name is missing.
    assert!(
        s.refused(frontend, &prune(&[1], Some(backend)))
            .contains("not one")
    );
    assert!(
        s.refused(tech, &prune(&[1, 9], Some(backend)))
            .contains("there is no entry 9")
    );
    assert!(
        s.refused(tech, &prune(&[], Some(backend)))
            .contains("name the entries")
    );
    s.state = s.folds(tech, &prune(&[1], Some(backend)));
    assert_eq!(texts(&s, backend), [(3, "c".into())]);
    // The next entry does not reuse a number.
    s.state = s.folds(backend, &write("d", None));
    assert_eq!(texts(&s, backend), [(3, "c".into()), (4, "d".into())]);
}

#[test]
fn memories_are_read_by_their_owner_the_manager_above_and_the_chief() {
    let s = scene();
    let read = |agent| ToolCall::ReadMemories { agent };
    let (ceo, tech, backend, frontend) = (s.f.ceo, s.f.tech, s.f.backend, s.f.frontend);
    assert!(s.call(backend, &read(backend)).is_ok(), "its own");
    assert!(
        s.call(tech, &read(backend)).is_ok(),
        "a lead reads its worker's"
    );
    assert!(
        s.call(ceo, &read(backend)).is_ok(),
        "the chief reads anyone's"
    );
    assert!(
        s.refused(frontend, &read(backend))
            .contains("you read your own memory and your direct reports'")
    );
    assert!(s.refused(backend, &read(tech)).contains("neither"));
}

#[test]
fn a_promotion_names_the_live_entry_it_copies_and_is_a_managers_alone() {
    let mut s = scene();
    let (backend, tech, frontend, ceo) = (s.f.backend, s.f.tech, s.f.frontend, s.f.ceo);
    s.state = s.folds(
        backend,
        &write("run `make seed` before the api tests", Some(1)),
    );
    let promote = |agent, prune| ToolCall::Promote {
        agent,
        entry: ScratchId(1),
        note: NoteName("Test-Setup".into()),
        prune,
    };
    let plan = s
        .call(tech, &promote(backend, true))
        .expect("its lead promotes");
    let held = s
        .state
        .agent(backend)
        .unwrap()
        .scratchpad
        .entry(ScratchId(1))
        .unwrap()
        .clone();
    assert_eq!(
        plan.memory,
        Some(MemoryPlan::Promote {
            agent: backend,
            entry: held,
            note: NoteName("test-setup.md".into()),
            prune: true,
        })
    );
    assert!(plan.events.is_empty(), "the commit is not known yet");
    assert!(
        s.call(ceo, &promote(backend, false)).is_ok(),
        "the chief too"
    );
    assert!(
        s.refused(frontend, &promote(backend, false))
            .contains("only managers")
    );
    assert!(
        s.refused(backend, &promote(backend, false))
            .contains("only managers")
    );
    let missing = ToolCall::Promote {
        agent: backend,
        entry: ScratchId(7),
        note: NoteName("x".into()),
        prune: false,
    };
    assert!(s.refused(tech, &missing).contains("has no entry 7"));
    s.clock.advance(Duration::from_secs(3600));
    assert!(
        s.refused(tech, &promote(backend, false))
            .contains("has no entry 1 in its scratchpad, or it has expired")
    );
}

#[test]
fn only_the_writer_writes_its_entries_in_the_fold() {
    let mut s = scene();
    let backend = s.f.backend;
    s.state = s.folds(backend, &write("a", None));
    let forged = x100_core::event::Envelope {
        seq: x100_core::event::Seq(s.state.seq().unwrap().0 + 1),
        at: s.clock.now(),
        by: x100_core::party::Actor::Agent(s.f.frontend),
        event: ProjectEvent::ScratchUpdated {
            agent: backend,
            entry: ScratchId(1),
            text: "not yours".into(),
            expires: None,
        },
    };
    let err = s
        .state
        .apply(&forged)
        .expect_err("another agent's update does not fold");
    assert!(
        err.to_string()
            .contains("written and updated by that agent alone"),
        "{err}"
    );
}
