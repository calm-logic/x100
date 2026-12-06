use std::fs;
use std::path::{Path, PathBuf};

const DEFERRED_WIRE_KEYS: [&str; 4] = [
    "chief_and_leads_below",
    "chief_range_set",
    "tool.team_change.chief",
    "ChiefRated",
];

const TEST_ATTRIBUTE: &str = "#[cfg(test)]";

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let in_tests = path.components().any(|c| c.as_os_str() == "tests");
        if name.ends_with(".rs") && !in_tests && !name.contains("tests") && name != "testing.rs" {
            out.push(path);
        }
    }
}

fn literals(source: &str) -> Vec<String> {
    let chars: Vec<char> = source.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    let mut depth = 0usize;
    let mut test_item_next = false;
    let mut skipping_from: Option<usize> = None;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let in_test = skipping_from.is_some();
        if c == '#'
            && chars[i..]
                .iter()
                .take(TEST_ATTRIBUTE.len())
                .collect::<String>()
                == TEST_ATTRIBUTE
        {
            test_item_next = true;
            i += TEST_ATTRIBUTE.len();
        } else if c == '{' {
            if test_item_next && skipping_from.is_none() {
                skipping_from = Some(depth);
            }
            test_item_next = false;
            depth += 1;
            i += 1;
        } else if c == '}' {
            depth = depth.saturating_sub(1);
            if skipping_from == Some(depth) {
                skipping_from = None;
            }
            i += 1;
        } else if c == ';' {
            test_item_next = false;
            i += 1;
        } else if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if c == 'r' && matches!(next, Some('"' | '#')) {
            let mut j = i + 1;
            let mut hashes = 0;
            while chars.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) != Some(&'"') {
                i += 1;
                continue;
            }
            let start = j + 1;
            let mut end = start;
            while end < chars.len() {
                let closes =
                    chars[end] == '"' && (0..hashes).all(|h| chars.get(end + 1 + h) == Some(&'#'));
                if closes {
                    break;
                }
                end += 1;
            }
            if !in_test {
                found.push(chars[start..end.min(chars.len())].iter().collect());
            }
            i = end + 1 + hashes;
        } else if c == '"' {
            let mut end = i + 1;
            while end < chars.len() && chars[end] != '"' {
                end += if chars[end] == '\\' { 2 } else { 1 };
            }
            if !in_test {
                found.push(chars[i + 1..end.min(chars.len())].iter().collect());
            }
            i = end + 1;
        } else if c == '\'' && next == Some('\\') {
            let close = (i + 2..chars.len().min(i + 12)).find(|j| chars[*j] == '\'');
            i = close.map_or(i + 1, |j| j + 1);
        } else if c == '\'' && chars.get(i + 2) == Some(&'\'') {
            i += 3;
        } else {
            i += 1;
        }
    }
    found
}

fn without_placeholders(literal: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in literal.chars() {
        match c {
            '{' => inside = true,
            '}' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

#[test]
fn no_string_in_the_source_says_chief_outside_the_deferred_wire_keys() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for entry in fs::read_dir(&crates).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            sources(&src, &mut files);
        }
    }
    let mut hits = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        for literal in literals(&text) {
            let mut said = without_placeholders(&literal).to_lowercase();
            for key in DEFERRED_WIRE_KEYS {
                said = said.replace(&key.to_lowercase(), "");
            }
            if said.contains("chief") {
                hits.push(format!("{}: {literal}", file.display()));
            }
        }
    }
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn the_protocol_document_and_the_method_descriptions_say_no_chief_outside_the_deferred_wire_keys() {
    let proto = Path::new(env!("CARGO_MANIFEST_DIR")).join("../x100-proto");
    let document = fs::read_to_string(proto.join("PROTOCOL.md")).unwrap();
    let methods = fs::read_to_string(proto.join("src/methods.rs")).unwrap();
    let described: String = methods
        .lines()
        .filter(|l| l.trim_start().starts_with("///"))
        .collect::<Vec<_>>()
        .join("\n");
    for (name, text) in [("PROTOCOL.md", document), ("methods.rs", described)] {
        let mut said = text.to_lowercase();
        for key in DEFERRED_WIRE_KEYS {
            said = said.replace(&key.to_lowercase(), "");
        }
        assert!(!said.contains("chief"), "{name} says chief");
    }
}
