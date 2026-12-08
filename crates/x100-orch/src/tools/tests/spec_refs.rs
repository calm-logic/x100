use x100_core::id::SpecId;
use x100_core::spec::SpecStatus;
use x100_core::tool::SpecRef;

use super::*;

fn with_spec(s: &mut Scene, code: &str) -> SpecId {
    let doc = ToolCall::WriteSpecDoc {
        id: None,
        title: "Architecture".into(),
        description: "Core architecture specs".into(),
        status: SpecStatus::Draft,
    };
    s.state = s.folds(s.f.lead, &doc);
    let doc_id = s
        .state
        .spec_docs()
        .find(|d| d.doc.title == "Architecture")
        .expect("the document is written")
        .doc
        .id;
    let upsert = ToolCall::UpsertSpec {
        id: None,
        doc: doc_id,
        code: Some(code.into()),
        title: "Event log".into(),
        body: "All state derives from append-only events.".into(),
        category: "Storage".into(),
        subcategory: None,
        order: Some(0),
        status: SpecStatus::Approved,
    };
    s.state = s.folds(s.f.lead, &upsert);
    s.state
        .spec_entities()
        .find(|rec| rec.spec.code.as_deref() == Some(code))
        .expect("the item is written")
        .spec
        .id
}

fn raise_root(named: &str) -> ToolCall {
    ToolCall::RaiseTask {
        title: "Log the events".into(),
        ask: "Keep the log.".into(),
        part: None,
        attachments: vec![],
        parent: None,
        serves: None,
        spec_links: vec![],
        spec_ids: vec![SpecRef(named.into())],
        codebases: vec![],
        size: None,
    }
}

fn opened(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

fn linked_ids(s: &ProjectState, title: &str) -> Vec<SpecId> {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .spec_ids()
        .to_vec()
}

#[test]
fn a_root_task_names_its_spec_by_code_or_by_id_and_the_same_spec_comes_back() {
    let mut s = scene();
    let spec = with_spec(&mut s, "ARCH-7");

    s.state = s.folds(s.f.lead, &raise_root("arch-7"));
    assert_eq!(linked_ids(&s.state, "Log the events"), vec![spec]);

    let mut by_id = raise_root(&spec.to_string());
    if let ToolCall::RaiseTask { title, .. } = &mut by_id {
        *title = "Log the events again".into();
    }
    s.state = s.folds(s.f.lead, &by_id);
    assert_eq!(linked_ids(&s.state, "Log the events again"), vec![spec]);

    let found = s
        .call(
            s.f.backend,
            &ToolCall::SearchTasks {
                filter: x100_core::task_search::TaskFilter {
                    spec: Some("ARCH-7".into()),
                    ..Default::default()
                },
            },
        )
        .expect("a worker may search by spec");
    let reply: serde_json::Value = serde_json::from_str(found.reply.as_deref().unwrap()).unwrap();
    assert_eq!(reply["total"], 2, "{reply}");
}

#[test]
fn a_code_that_names_no_spec_or_more_than_one_is_refused_by_name() {
    let mut s = scene();
    with_spec(&mut s, "ARCH-7");
    let why = s.refused(s.f.lead, &raise_root("ARCH-99"));
    assert!(why.contains("ARCH-99"), "{why}");
    let why = s.refused(s.f.lead, &raise_root("spc_01M8MZZZZZZZZZZZZZZZZZZZZZ"));
    assert!(why.contains("there is no specification"), "{why}");
}

#[test]
fn delegate_and_update_take_a_spec_by_its_code() {
    let mut s = scene();
    let spec = with_spec(&mut s, "ARCH-7");
    let delegate = ToolCall::Delegate {
        to: Delegatee::Child(s.f.tech),
        task: Delegated::New {
            title: "Log in Tech".into(),
            ask: "Do it.".into(),
            attachments: vec![],
            parent: None,
            spec_links: vec![],
            spec_ids: vec![SpecRef("ARCH-7".into())],
            codebases: vec![],
        },
        effort: Effort::Medium,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.folds(s.f.lead, &delegate);
    let task = opened(&s.state, "Log in Tech");
    assert_eq!(s.state.task(task).unwrap().spec_ids(), &[spec]);

    let other = with_spec_code(&mut s, "ARCH-8");
    let update = ToolCall::UpdateTask {
        task,
        progress: Some(progress()),
        effort: None,
        spec_links: None,
        spec_ids: Some(vec![SpecRef("arch-8".into())]),
    };
    s.state = s.folds(s.f.tech, &update);
    assert_eq!(s.state.task(task).unwrap().spec_ids(), &[other]);
}

fn with_spec_code(s: &mut Scene, code: &str) -> SpecId {
    let doc = s
        .state
        .spec_docs()
        .find(|d| d.doc.title == "Architecture")
        .expect("the document exists")
        .doc
        .id;
    let upsert = ToolCall::UpsertSpec {
        id: None,
        doc,
        code: Some(code.into()),
        title: "Sandbox".into(),
        body: "Workers run inside isolated sandboxes.".into(),
        category: "Security".into(),
        subcategory: None,
        order: Some(1),
        status: SpecStatus::Draft,
    };
    s.state = s.folds(s.f.lead, &upsert);
    s.state
        .spec_entities()
        .find(|rec| rec.spec.code.as_deref() == Some(code))
        .expect("the item is written")
        .spec
        .id
}

#[test]
fn a_manager_relinks_a_task_it_handed_on_whole_and_the_holder_keeps_its_progress() {
    let mut s = scene();
    let spec = with_spec(&mut s, "ARCH-7");
    let other = with_spec_code(&mut s, "ARCH-8");

    s.state = s.folds(
        s.f.lead,
        &ToolCall::Delegate {
            to: Delegatee::Child(s.f.tech),
            task: new_task("Hand me this"),
            effort: Effort::Medium,
            priority: Default::default(),
            models: vec![],
            size: None,
            fresh: false,
        },
    );
    let task = opened(&s.state, "Hand me this");
    s.state = s.folds(
        s.f.tech,
        &ToolCall::Delegate {
            to: Delegatee::Child(s.f.frontend),
            task: Delegated::Held(task),
            effort: Effort::Low,
            priority: Default::default(),
            models: vec![],
            size: None,
            fresh: false,
        },
    );
    let note = Progress {
        note: "Frontend's own note.".into(),
        done: Some(x100_core::money::Percent::new(30).unwrap()),
    };
    s.state = s.folds(
        s.f.frontend,
        &ToolCall::UpdateTask {
            task,
            progress: Some(note.clone()),
            effort: None,
            spec_links: None,
            spec_ids: None,
        },
    );

    let relink = ToolCall::UpdateTask {
        task,
        progress: Some(Progress {
            note: "Tech's note, not recorded.".into(),
            done: None,
        }),
        effort: None,
        spec_links: None,
        spec_ids: Some(vec![SpecRef("ARCH-8".into())]),
    };
    s.state = s.folds(s.f.tech, &relink);
    let rec = s.state.task(task).unwrap();
    assert_eq!(rec.spec_ids(), &[other]);
    assert_ne!(spec, other);
    assert_eq!(
        rec.progress.as_ref().map(|p| p.note.as_str()),
        Some("Frontend's own note."),
        "the holder's note stands"
    );

    let why = s.refused(s.f.backend, &relink);
    assert!(why.contains("not yours"), "{why}");
    let why = s.refused(s.f.product, &relink);
    assert!(
        why.contains("not yours") || why.contains("not in progress"),
        "{why}"
    );
}

#[test]
fn a_code_that_two_specs_share_is_refused_and_the_id_still_names_one() {
    let mut s = scene();
    let brd = ToolCall::WriteSpec {
        spec: SpecKind::Brd,
        status: SpecStatus::Draft,
        body: "# BRD\n- ARCH-7 The builder controls the team.\n".into(),
    };
    s.state = s.folds(s.f.lead, &brd);
    let first_class = with_spec(&mut s, "ARCH-7");
    let legacy = s
        .state
        .spec_entities()
        .find(|rec| rec.spec.code.as_deref() == Some("ARCH-7") && rec.spec.id != first_class)
        .map(|rec| rec.spec.id)
        .expect("the legacy item is written");
    let why = s.refused(s.f.lead, &raise_root("ARCH-7"));
    assert!(why.contains("more than one specification"), "{why}");
    s.state = s.folds(s.f.lead, &raise_root(&legacy.to_string()));
    assert_eq!(linked_ids(&s.state, "Log the events"), vec![legacy]);
}
