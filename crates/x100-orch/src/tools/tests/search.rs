//! `search_tasks` and `read_task` as an agent calls them: the replies the fold's own tasks give,
//! read by any agent, with the same numbers the roadmap shows, and the refusals a bad filter or
//! an unknown task get.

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
            status: vec![TaskStatus::NewIdea],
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
        .filter(|t| matches!(t.state, TaskState::NewIdea))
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
        assert_eq!(m["status"], "new_idea");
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
    let found = reply(&s.call(s.f.ceo, &call).unwrap());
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
        .call(s.f.ceo, &bad)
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
            s.f.ceo,
            &ToolCall::ReadTask {
                task: "T-999".into(),
            },
        )
        .expect_err("no such task");
    assert!(missing.contains("T-999"), "{missing}");
    let neither = s
        .call(
            s.f.ceo,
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
        .find(|t| matches!(t.state, TaskState::NewIdea))
        .map(|t| t.task.id)
        .expect("the scene has a planned task to find");
    let found = reply(
        &s.call(
            s.f.ceo,
            &ToolCall::SearchTasks {
                filter: TaskFilter {
                    status: vec![TaskStatus::NewIdea],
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
