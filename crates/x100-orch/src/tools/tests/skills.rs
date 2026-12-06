use x100_core::event::{Envelope, Seq};
use x100_core::fold::ProjectState;
use x100_core::skill::SkillName;
use x100_core::tool::ToolCall;

use super::scene;
use crate::tools::RecallPlan;

#[test]
fn skill_and_log_calls_plan_recall_work_and_leave_events_to_it() {
    let s = scene();
    let load = ToolCall::LoadSkill {
        name: SkillName("design".into()),
    };
    let plan = s.call(s.f.tech, &load).expect("allowed");
    assert!(plan.events.is_empty());
    assert_eq!(
        plan.recall,
        Some(RecallPlan::LoadSkill {
            name: SkillName("design".into()),
        })
    );
    let search = ToolCall::SearchLog {
        query: "  vite  ".into(),
        limit: Some(500),
    };
    let plan = s.call(s.f.backend, &search).expect("any agent may search");
    assert!(matches!(
        plan.recall,
        Some(RecallPlan::SearchLog { limit: 50, .. })
    ));
}

#[test]
fn skill_and_log_calls_refuse_invalid_names_and_empty_queries() {
    let s = scene();
    let bad = ToolCall::LoadSkill {
        name: SkillName("../design".into()),
    };
    assert!(s.refused(s.f.tech, &bad).contains("not a skill name"));
    let empty = ToolCall::SearchLog {
        query: "   ".into(),
        limit: None,
    };
    assert!(s.refused(s.f.tech, &empty).contains("no words"));
}

#[test]
fn load_skill_and_search_log_work_without_a_code_directory() {
    let mut s = scene();
    let log: Vec<_> =
        s.f.log
            .iter()
            .filter(|e| !matches!(e.event, x100_core::event::ProjectEvent::CodeDirSet { .. }))
            .enumerate()
            .map(|(i, e)| Envelope {
                seq: Seq(i as u64 + 1),
                ..e.clone()
            })
            .collect();
    s.state = ProjectState::fold(&log).expect("the history folds without it");
    assert!(s.state.project().unwrap().code_dir.is_none());
    let load = ToolCall::LoadSkill {
        name: SkillName("design".into()),
    };
    assert!(s.call(s.f.tech, &load).is_ok());
    let search = ToolCall::SearchLog {
        query: "vite".into(),
        limit: None,
    };
    assert!(s.call(s.f.tech, &search).is_ok());
}

#[test]
fn no_note_or_scratchpad_tool_remains_in_catalogue_or_parser() {
    use crate::tools::Tool;
    use serde_json::json;

    const REMOVED: [&str; 8] = [
        "remember",
        "read_note",
        "search_notes",
        "scratch_write",
        "scratch_update",
        "scratch_prune",
        "promote",
        "read_memories",
    ];
    for name in REMOVED {
        assert_eq!(Tool::named(name), None, "{name} must not exist");
        assert!(
            ToolCall::from_model(json!({ name: {} })).is_err(),
            "{name} must not parse as a ToolCall"
        );
    }
    for tool in Tool::ALL {
        let name = tool.name();
        assert!(!REMOVED.contains(&name), "{name} in Tool::ALL");
        assert!(!name.contains("scratch"), "{name} in Tool::ALL");
        assert!(!name.contains("note"), "{name} in Tool::ALL");
        assert!(!name.contains("memor"), "{name} in Tool::ALL");
    }
}
