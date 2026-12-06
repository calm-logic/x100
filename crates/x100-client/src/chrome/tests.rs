use super::*;

const SCREENS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/screens");

fn screen(name: &str) -> Vec<String> {
    let text = std::fs::read_to_string(format!("{SCREENS}/{name}.txt")).expect("a screen");
    let mut lines = text.lines();
    let size = lines.next().expect("its size");
    let rows: usize = size.split('x').nth(1).unwrap().parse().unwrap();
    let screen: Vec<String> = lines.map(str::to_owned).collect();
    assert_eq!(screen.len(), rows, "{name}");
    screen
}

const MOMENTS: [&str; 8] = [
    "working-100x40",
    "idle-100x40",
    "tall-120x50",
    "short-100x14",
    "short-working-100x14",
    "narrow-working-48x30",
    "narrow-48x30",
    "ended-70x20",
];

struct Expected {
    chrome: Chrome,
    name: &'static str,
    hidden: &'static [&'static str],
}

const PROGRAMS: [Expected; 2] = [
    Expected {
        chrome: Chrome::ClaudeCode,
        name: "claude",
        hidden: &["bypass permissions", "paste again to expand", "/effort"],
    },
    Expected {
        chrome: Chrome::Codex,
        name: "codex",
        hidden: &["Ask Codex to do anything", "for shortcuts", "GPT-6-Luna"],
    },
];

#[test]
fn each_programs_box_and_hints_are_found_at_every_moment_and_size() {
    for p in PROGRAMS {
        for moment in MOMENTS {
            let name = format!("{}-{moment}", p.name);
            let rows = screen(&name);
            let hidden = p.chrome.rows(&rows);
            let effort = rows.iter().any(|r| r.ends_with("/effort"));
            assert_eq!(hidden, if effort { 6 } else { 5 }, "{name}");
            let (shown, box_rows) = rows.split_at(rows.len() - hidden);
            for text in p.hidden {
                assert!(!shown.iter().any(|r| r.contains(text)), "{name}: {text}");
            }
            assert!(
                box_rows
                    .iter()
                    .any(|r| p.hidden.iter().any(|t| r.contains(t))),
                "{name}: {box_rows:?}"
            );
            let prompt = box_rows
                .iter()
                .filter(|r| r.starts_with('❯') || r.starts_with('›'))
                .count();
            assert_eq!(prompt, 1, "{name}: the prompt is hidden");
            let last = shown.iter().rev().find(|r| !r.trim().is_empty()).unwrap();
            if moment.contains("working") {
                assert!(
                    shown
                        .iter()
                        .any(|r| r.contains("tokens)") || r.contains("esc to interrupt")),
                    "{name}: the working line is shown"
                );
            } else {
                assert!(
                    ["done", "Worked for", "Setting it up."]
                        .iter()
                        .any(|t| last.contains(t)),
                    "{name}: {last:?}"
                );
            }
        }
    }
}

#[test]
fn a_screen_without_the_box_hides_nothing() {
    for p in PROGRAMS {
        let rows = screen(&format!("{}-idle-100x40", p.name));
        let output = &rows[..rows.len() - 5];
        assert_eq!(p.chrome.rows(output), 0, "{}", p.name);
        assert_eq!(p.chrome.rows::<&str>(&[]), 0);
        assert_eq!(p.chrome.rows(&["", "", ""]), 0);
    }
    assert_eq!(Chrome::Codex.rows(&screen("claude-idle-100x40")), 0);
    assert_eq!(Chrome::ClaudeCode.rows(&screen("codex-idle-100x40")), 0);
}

#[test]
fn output_with_rules_dashes_or_a_prompt_mark_hides_nothing() {
    let rule = "─".repeat(60);
    let screens: Vec<Vec<String>> = vec![
        vec![
            "Here is the diff:".into(),
            rule.clone(),
            "❯ a quoted prompt".into(),
            rule.clone(),
            "".into(),
            "  after the rule".into(),
            "● Done.".into(),
            "  More output.".into(),
            "  And more.".into(),
            "  The last line.".into(),
        ],
        vec![
            "● A table:".into(),
            rule.clone(),
            "  a | b".into(),
            rule.clone(),
            "".into(),
            "  that was it".into(),
        ],
        vec![
            "-".repeat(60),
            "> quoted".into(),
            "-".repeat(60),
            "".into(),
            "  ⏵⏵ bypass permissions on (shift+tab to cycle)".into(),
        ],
        vec![
            "".into(),
            "› A message from the builder.".into(),
            "".into(),
            "• Called x100.message".into(),
            "  └ {}".into(),
        ],
        vec![
            "".into(),
            "> quoted".into(),
            "".into(),
            "  a hint-like line".into(),
        ],
    ];
    for rows in &screens {
        for chrome in [Chrome::ClaudeCode, Chrome::Codex] {
            assert_eq!(chrome.rows(rows), 0, "{chrome:?} on {rows:#?}");
        }
    }
}
