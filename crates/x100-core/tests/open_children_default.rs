use x100_core::action::AskMeAbout;
use x100_core::money::Money;
use x100_core::project::{MAX_DELEGATION_DEPTH, MAX_OPEN_CHILDREN, Settings};

fn new_project_settings() -> Settings {
    Settings {
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(50),
        allowed: Default::default(),
        reflection: Default::default(),
        review: Default::default(),
        sandbox: Default::default(),
        remote_repo: false,
        after_merge: None,
        pipeline: Vec::new(),
        specs: true,
        spec_dir: "specs".into(),
        effort: x100_core::effort::EffortRange::NEW_PROJECT,
        max_delegation_depth: MAX_DELEGATION_DEPTH,
        max_open_children: MAX_OPEN_CHILDREN,
        code_mode: false,
    }
}

#[test]
fn a_new_project_allows_thirty_two_open_children() {
    assert_eq!(new_project_settings().max_open_children, 32);
}

#[test]
fn a_stored_project_keeps_its_explicit_open_children_limit() {
    let mut stored = serde_json::to_value(new_project_settings()).unwrap();
    stored["max_open_children"] = 6.into();
    let read: Settings = serde_json::from_value(stored).unwrap();
    assert_eq!(read.max_open_children, 6);
}

#[test]
fn a_stored_project_without_the_field_reads_the_default() {
    let mut stored = serde_json::to_value(new_project_settings()).unwrap();
    stored.as_object_mut().unwrap().remove("max_open_children");
    let read: Settings = serde_json::from_value(stored).unwrap();
    assert_eq!(read.max_open_children, 32);
}

#[test]
fn a_stored_project_without_code_mode_reads_it_off() {
    let mut stored = serde_json::to_value(new_project_settings()).unwrap();
    stored.as_object_mut().unwrap().remove("code_mode");
    let read: Settings = serde_json::from_value(stored).unwrap();
    assert!(!read.code_mode);
}
