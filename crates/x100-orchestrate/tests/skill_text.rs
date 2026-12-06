mod common;

use common::Rig;
use x100_skills::{BUILTIN, ORCHESTRATE, ORCHESTRATE_PLAN};

fn text_of(name: &str) -> &'static str {
    BUILTIN.iter().find(|(n, _)| *n == name).unwrap().1
}

pub fn example_of(skill: &str) -> String {
    let text = text_of(skill);
    let start = text.find("```yaml\n").expect("the skill has an example") + "```yaml\n".len();
    let end = start + text[start..].find("\n```").expect("the example ends");
    format!("{}\n", &text[start..end])
}

#[test]
fn the_example_in_the_skill_validates_and_names_real_skills() {
    let example = example_of(ORCHESTRATE_PLAN);
    let rig = Rig::with(&example);
    let out = rig.json(&["validate"]);
    assert_eq!(out["ok"], true);
    assert_eq!(out["nodes"], 5);

    let builtin: Vec<&str> = BUILTIN.iter().map(|(n, _)| *n).collect();
    let claim = rig.json(&["claim"]);
    assert_eq!(claim["claimed"][0]["id"], "contract");
    for named in ["build-and-verify", "design"] {
        assert!(builtin.contains(&named), "{named} is not a built-in skill");
        assert!(example.contains(named));
    }
}

#[test]
fn the_example_is_the_one_the_tests_run_the_helper_on() {
    assert_eq!(
        example_of(ORCHESTRATE_PLAN),
        common::PLAN,
        "the skill's example drifted from the tested one"
    );
}

#[test]
fn every_helper_command_the_skills_name_exists() {
    let usage = Rig::with(common::PLAN).at(0, &[]).unwrap_err();
    for skill in [ORCHESTRATE_PLAN, ORCHESTRATE] {
        let text = text_of(skill);
        let mut seen = 0;
        for (at, _) in text.match_indices("orchestrate-helper ") {
            let rest = &text[at + "orchestrate-helper ".len()..];
            let word: String = rest
                .chars()
                .take_while(|c| c.is_ascii_lowercase())
                .collect();
            if word.is_empty() {
                continue;
            }
            seen += 1;
            assert!(
                usage.lines().any(|l| l.trim_start().starts_with(&word)),
                "{skill} names `orchestrate-helper {word}`, which the helper does not have:\n{usage}"
            );
        }
        assert!(seen > 0, "{skill} names no helper command");
    }
}

#[test]
fn every_helper_command_is_named_in_the_skills() {
    let usage = Rig::with(common::PLAN).at(0, &[]).unwrap_err();
    let both = format!("{}\n{}", text_of(ORCHESTRATE_PLAN), text_of(ORCHESTRATE));
    for line in usage.lines().skip(1) {
        let command = line.split_whitespace().next().unwrap();
        assert!(
            both.contains(&format!("orchestrate-helper {command}"))
                || both.contains(&format!("`{command} ")),
            "no skill names the command `{command}`"
        );
    }
}
