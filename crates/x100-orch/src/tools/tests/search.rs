use serde_json::Value;
use x100_core::task::TaskState;
use x100_core::task_search::{self, TaskFilter, TaskStatus};

use super::*;

fn reply(plan: &Plan) -> Value {
    serde_json::from_str(plan.reply.as_deref().expect("a reply")).expect("the reply is JSON")
}

fn number_of(s: &Scene, task: TaskId) -> String {
    task_search::number_of(&s.state, task)
        .map(x100_core::task::task_code)
        .expect("the task is opened")
}

#[test]
fn search_tasks_lists_the_matches_with_the_roadmap_numbers_and_their_total() {
    let s = scene();
    let call = ToolCall::SearchTasks {
        filter: TaskFilter {
            status: vec![TaskStatus::Open],
            ..Default::default()
        },
    };
    let plan = s
        .call(s.f.backend, &call)
        .expect("a worker may search the tasks");
    let found = reply(&plan);
    let planned: Vec<TaskId> = s
        .state
        .opened_tasks()
        .into_iter()
        .filter(|t| matches!(t.state, TaskState::Open))
        .map(|t| t.task.id)
        .collect();
    assert_eq!(found["total"], planned.len(), "{found}");
    let listed: Vec<&str> = found["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["task"].as_str().unwrap())
        .collect();
    let expected: Vec<String> = planned.iter().map(ToString::to_string).collect();
    assert_eq!(
        listed,
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );
    for m in found["matches"].as_array().unwrap() {
        assert_eq!(m["status"], "open");
        let task: TaskId = m["task"].as_str().unwrap().parse().unwrap();
        assert_eq!(
            m["number"],
            number_of(&s, task),
            "the number is the roadmap's"
        );
    }
}

#[test]
fn search_tasks_by_a_title_word_finds_the_task_and_an_unknown_parent_is_refused() {
    let s = scene();
    let title = s.state.task(s.f.site).unwrap().task.title.clone();
    let word = title.split_whitespace().next().unwrap().to_owned();
    let call = ToolCall::SearchTasks {
        filter: TaskFilter {
            query: Some(word),
            ..Default::default()
        },
    };
    let found = reply(&s.call(s.f.lead, &call).unwrap());
    let listed: Vec<&str> = found["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["task"].as_str().unwrap())
        .collect();
    assert!(listed.contains(&s.f.site.to_string().as_str()), "{found}");

    let bad = ToolCall::SearchTasks {
        filter: TaskFilter {
            parent: Some("T-999".into()),
            ..Default::default()
        },
    };
    let refused = s
        .call(s.f.lead, &bad)
        .expect_err("an unknown parent is refused");
    assert!(refused.contains("T-999"), "{refused}");
}

#[test]
fn read_task_gives_the_task_whole_by_its_id_and_by_its_number_alike() {
    let s = scene();
    let by_id = reply(
        &s.call(
            s.f.backend,
            &ToolCall::ReadTask {
                task: s.f.site.to_string(),
            },
        )
        .expect("a worker may read a task"),
    );
    let by_number = reply(
        &s.call(
            s.f.backend,
            &ToolCall::ReadTask {
                task: number_of(&s, s.f.site),
            },
        )
        .unwrap(),
    );
    assert_eq!(by_id, by_number, "one task, however it is named");
    assert_eq!(by_id["task"], s.f.site.to_string());
    assert_eq!(by_id["number"], number_of(&s, s.f.site));
    assert!(
        by_id["thread"].is_array(),
        "the whole thread is there: {by_id}"
    );
    assert!(by_id["status"].is_string());
    assert!(by_id.get("ask").is_some());
}

#[test]
fn read_task_refuses_an_unknown_task_and_a_name_that_is_neither_an_id_nor_a_number() {
    let s = scene();
    let missing = s
        .call(
            s.f.lead,
            &ToolCall::ReadTask {
                task: "T-999".into(),
            },
        )
        .expect_err("no such task");
    assert!(missing.contains("T-999"), "{missing}");
    let neither = s
        .call(
            s.f.lead,
            &ToolCall::ReadTask {
                task: "the site".into(),
            },
        )
        .expect_err("neither form");
    assert!(neither.contains("neither"), "{neither}");
}

#[test]
fn a_planned_task_is_found_under_new_idea_with_the_id_a_discard_needs() {
    let s = scene();
    let planned = s
        .state
        .opened_tasks()
        .into_iter()
        .find(|t| matches!(t.state, TaskState::Open))
        .map(|t| t.task.id)
        .expect("the scene has a planned task to find");
    let found = reply(
        &s.call(
            s.f.lead,
            &ToolCall::SearchTasks {
                filter: TaskFilter {
                    status: vec![TaskStatus::Open],
                    ..Default::default()
                },
            },
        )
        .unwrap(),
    );
    let ids: Vec<&str> = found["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["task"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&planned.to_string().as_str()));
}

#[test]
fn search_tasks_shows_each_status_with_its_review_state() {
    let mut s = scene();
    let polish = ToolCall::Delegate {
        to: Delegatee::NewWorker {
            role: "Polish".into(),
            charter: "Polish the site.".into(),
            effort: None,
            manager: false,
            max_concurrency: None,
        },
        task: Delegated::New {
            title: "Polish the footer".into(),
            ask: "Do it.".into(),
            attachments: vec![],
            parent: Some(s.f.site),
            specs: vec![],
            codebases: vec![],
        },
        effort: x100_core::effort::Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.folds(s.f.tech, &polish);
    let footer = s
        .state
        .tasks()
        .find(|t| t.task.title == "Polish the footer")
        .map(|t| t.task.id)
        .expect("opened");
    let search = |status| {
        let call = ToolCall::SearchTasks {
            filter: TaskFilter {
                status: vec![status],
                ..Default::default()
            },
        };
        reply(
            &s.call(s.f.tech, &call)
                .expect("a lead may search the tasks"),
        )
    };
    let ids = |found: &Value, status: &str| -> Vec<TaskId> {
        found["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                assert_eq!(m["status"], status, "{m}");
                m["task"].as_str().unwrap().parse().unwrap()
            })
            .collect()
    };
    let pending = ids(&search(TaskStatus::Pending), "pending");
    assert!(pending.contains(&footer), "{pending:?}");
    let found = search(TaskStatus::InReview);
    assert!(ids(&found, "in_review").contains(&s.f.api));
    let api = found["matches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["task"] == serde_json::json!(s.f.api))
        .unwrap();
    assert_eq!(api["review"], "changes requested", "{api}");
    let in_progress = ids(&search(TaskStatus::InProgress), "in_progress");
    let mut held: Vec<TaskId> = s
        .state
        .opened_tasks()
        .into_iter()
        .filter(|t| matches!(t.state, TaskState::InProgress(_)))
        .map(|t| t.task.id)
        .collect();
    held.sort();
    let mut listed = in_progress.clone();
    listed.sort();
    assert_eq!(listed, held);
}

#[test]
fn search_tasks_takes_the_view_s_fields_and_free_text_as_the_model_writes_them() {
    let s = scene();
    let site = number_of(&s, s.f.site);
    let call: ToolCall = serde_json::from_value(serde_json::json!({
        "search_tasks": { "under": site, "level": ["story", "task"], "priority": "normal" }
    }))
    .expect("the call reads");
    let ToolCall::SearchTasks { filter } = &call else {
        panic!("a search: {call:?}")
    };
    assert_eq!(filter.priority, vec![x100_core::capacity::Priority::Normal]);
    let found = reply(&s.call(s.f.lead, &call).unwrap());
    let listed: Vec<String> = found["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["task"].as_str().unwrap().to_owned())
        .collect();
    let expected: Vec<String> = task_search::search(&s.state, filter)
        .unwrap()
        .matches
        .iter()
        .map(|m| m.task.task.id.to_string())
        .collect();
    assert!(!expected.is_empty(), "the site has work under it");
    assert_eq!(listed, expected);
    for id in &listed {
        let task = s.state.task(id.parse().unwrap()).unwrap();
        assert!(
            task_search::ancestors(&s.state, task).any(|a| a == s.f.site),
            "{id} is under the site"
        );
    }

    let under = s.state.task(listed[0].parse().unwrap()).unwrap();
    let word = under
        .task
        .ask
        .split_whitespace()
        .max_by_key(|w| w.len())
        .unwrap()
        .to_owned();
    let call: ToolCall = serde_json::from_value(serde_json::json!({
        "search_tasks": { "query": word.to_uppercase(), "under": site }
    }))
    .unwrap();
    let found = reply(&s.call(s.f.lead, &call).unwrap());
    assert!(
        found["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["task"] == listed[0].as_str()),
        "`{word}` from the description finds it: {found}"
    );
}

#[test]
fn with_specs_off_a_tasks_links_are_hidden_from_its_read_and_its_search_and_shown_again_when_on() {
    let mut s = scene();
    let site = s.f.site;
    let set = |s: &mut Scene, event: x100_core::event::ProjectEvent| {
        let mut state = s.state.clone();
        let mut seq = state.seq().unwrap().0;
        s.append(
            &mut state,
            &mut seq,
            vec![(x100_core::party::Actor::Builder, event)],
            false,
        );
        s.state = state;
    };
    set(
        &mut s,
        x100_core::event::ProjectEvent::Task {
            task: site,
            event: x100_core::task::TaskEvent::SpecsSet(vec![super::link("specs/zinnia.md#bloom")]),
        },
    );
    let read = |s: &Scene| {
        reply(
            &s.call(
                s.f.backend,
                &ToolCall::ReadTask {
                    task: site.to_string(),
                },
            )
            .unwrap(),
        )["specs"]
            .clone()
    };
    let by_query = |s: &Scene| {
        let found = reply(
            &s.call(
                s.f.backend,
                &ToolCall::SearchTasks {
                    filter: TaskFilter {
                        query: Some("zinnia".into()),
                        ..Default::default()
                    },
                },
            )
            .unwrap(),
        );
        found["total"].as_u64().unwrap()
    };
    assert_eq!(read(&s), serde_json::json!(["specs/zinnia.md#bloom"]));
    assert_eq!(by_query(&s), 1);
    let specs = |on| {
        x100_core::event::ProjectEvent::SettingChanged(x100_core::project::SettingChange::Specs(on))
    };
    set(&mut s, specs(false));
    assert_eq!(read(&s), serde_json::json!([]));
    assert_eq!(by_query(&s), 0);
    set(&mut s, specs(true));
    assert_eq!(read(&s), serde_json::json!(["specs/zinnia.md#bloom"]));
    assert_eq!(by_query(&s), 1);
}
