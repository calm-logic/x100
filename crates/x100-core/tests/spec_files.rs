use x100_core::spec::{
    SpecLink, code_matches, find, heading_index, headings, nearest, offered, under,
};

fn anchors(text: &str) -> Vec<String> {
    headings(text).into_iter().map(|h| h.anchor).collect()
}

fn found(text: &str, anchor: &str) -> Option<String> {
    find(&headings(text), anchor).map(|h| h.text.clone())
}

#[test]
fn a_heading_takes_githubs_anchor_and_a_repeat_takes_a_number() {
    let text = "# Product\n\nIntro.\n\n```md\n## Not a heading\n```\n\n## Signup\nText.\n## Signup\n### PRD-12: Sign up with *email*\n#not-a-heading\n";
    assert_eq!(
        anchors(text),
        ["product", "signup", "signup-1", "prd-12-sign-up-with-email"]
    );
    let levels: Vec<u8> = headings(text).into_iter().map(|h| h.level).collect();
    assert_eq!(levels, [1, 2, 2, 3]);
    assert_eq!(found(text, "signup-1").as_deref(), Some("Signup"));
}

#[test]
fn a_code_anchor_resolves_after_the_heading_is_reworded() {
    let before = "# Product\n## PRD-12: Signup\n";
    let after = "# Product\n## PRD-12: Sign up with an email address\n";
    assert_eq!(found(before, "prd-12").as_deref(), Some("PRD-12: Signup"));
    assert_eq!(
        found(after, "prd-12").as_deref(),
        Some("PRD-12: Sign up with an email address")
    );
    assert_eq!(
        found(before, "prd-12-signup").as_deref(),
        Some("PRD-12: Signup")
    );
    assert_eq!(found(after, "prd-12-signup"), None);
}

#[test]
fn a_code_anchor_never_takes_a_longer_code() {
    let both = "## PRD-120: Billing\n## PRD-12 Signup\n";
    assert_eq!(found(both, "prd-12").as_deref(), Some("PRD-12 Signup"));
    assert_eq!(found("## PRD-120: Billing\n", "prd-12"), None);
    for heading in [
        "PRD-12",
        "PRD-12: Signup",
        "PRD-12 - Signup",
        "PRD-12-Signup",
    ] {
        assert_eq!(
            found(&format!("## {heading}\n"), "prd-12").as_deref(),
            Some(heading),
            "{heading}"
        );
    }
}

#[test]
fn a_missing_anchor_offers_the_nearest_headings() {
    let hs = headings("# Product\n## Signup\n## Sign in\n## Billing\n## Shipping\n");
    assert_eq!(find(&hs, "sign-up"), None);
    let offered: Vec<&str> = nearest(&hs, "sign-up")
        .into_iter()
        .map(|h| h.anchor.as_str())
        .collect();
    assert_eq!(offered.first(), Some(&"signup"), "{offered:?}");
    assert!(offered.contains(&"sign-in"), "{offered:?}");
    assert!(offered.len() <= 5, "{offered:?}");
}

#[test]
fn a_link_is_a_markdown_path_and_an_anchor_kept_as_written() {
    let link = SpecLink::parse("specs/product.md#PRD-12").expect("a link");
    assert_eq!(link.path(), "specs/product.md");
    assert_eq!(link.anchor(), "PRD-12");
    assert_eq!(link.to_string(), "specs/product.md#PRD-12");
    let json = serde_json::to_string(&link).unwrap();
    assert_eq!(json, "\"specs/product.md#PRD-12\"");
    assert_eq!(serde_json::from_str::<SpecLink>(&json).unwrap(), link);
    for bad in [
        "specs/product.md",
        "specs/product.md#",
        "#signup",
        "/specs/product.md#signup",
        "specs/../product.md#signup",
        "specs/product.txt#signup",
        "specs/product.md#sign up",
    ] {
        assert!(SpecLink::parse(bad).is_err(), "{bad}");
        assert!(
            serde_json::from_str::<SpecLink>(&format!("\"{bad}\"")).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_spec_file_is_a_markdown_file_under_the_spec_folder() {
    assert!(under("specs", "specs/product.md"));
    assert!(under("specs", "specs/area/billing.md"));
    assert!(under("docs", "docs/PRODUCT.md"));
    assert!(!under("docs", "specs/product.md"));
    assert!(!under("specs", "specs.md"));
    assert!(!under("specs", "specsx/product.md"));
    assert!(!under("specs", "specs/notes.txt"));
}

fn texts(text: &str) -> Vec<String> {
    headings(text).into_iter().map(|h| h.text).collect()
}

#[test]
fn a_setext_heading_is_a_heading_and_counts_toward_a_repeat() {
    let text = "Signup\n======\n\nText.\n\nSign in\n-------\n\nNotes\n-----\n\n## Notes\n";
    assert_eq!(anchors(text), ["signup", "sign-in", "notes", "notes-1"]);
    let levels: Vec<u8> = headings(text).into_iter().map(|h| h.level).collect();
    assert_eq!(levels, [1, 2, 2, 2]);
}

#[test]
fn each_heading_knows_the_line_it_starts_on_and_a_fence_line_is_none() {
    let text = "Signup\n======\n\n```\n# Fenced\n```\n\n## Billing\nText.\n";
    let lines: Vec<usize> = headings(text).into_iter().map(|h| h.line).collect();
    assert_eq!(lines, [0, 7]);
}

#[test]
fn emphasis_inline_code_and_links_are_slugged_on_their_text() {
    let text = "## _Draft_ plan\n## __Strong__ words\n## The `specs` [folder](https://example.org/x) rule\n";
    assert_eq!(
        anchors(text),
        ["draft-plan", "strong-words", "the-specs-folder-rule"]
    );
    assert_eq!(
        texts(text),
        ["Draft plan", "Strong words", "The specs folder rule"]
    );
}

#[test]
fn a_heading_inside_a_fence_does_not_count_and_a_longer_fence_holds_a_shorter_one() {
    let text = "```md\n# Not a heading\n```\n\n````md\n```\n# Inside the example\n```\n````\n\n~~~\n## Tilde\n~~~\n\n## After\n";
    assert_eq!(anchors(text), ["after"]);
}

#[test]
fn the_slug_drops_punctuation_and_symbols_and_keeps_letters_marks_and_numbers() {
    let text = "## C++ & Rust: what's new?\n## Größe ändern\n## Emoji 🚀 launch\n## नमस्ते\n## <kbd>Ctrl</kbd> &amp; C\n## Step 2_b\n";
    assert_eq!(
        anchors(text),
        [
            "c--rust-whats-new",
            "größe-ändern",
            "emoji--launch",
            "नमस्ते",
            "ctrl--c",
            "step-2_b"
        ]
    );
}

#[test]
fn headings_in_a_block_quote_and_a_list_item_take_anchors() {
    assert_eq!(
        anchors("> ## Quoted\n\n- ## Listed\n"),
        ["quoted", "listed"]
    );
}

#[test]
fn a_code_two_headings_share_is_no_match_and_both_are_named() {
    let text = "## PRD-12: Signup\n## PRD-12: Billing\n";
    assert_eq!(found(text, "prd-12"), None);
    let hs = headings(text);
    let both: Vec<&str> = code_matches(&hs, "prd-12")
        .into_iter()
        .map(|h| h.anchor.as_str())
        .collect();
    assert_eq!(both, ["prd-12-signup", "prd-12-billing"]);
    assert_eq!(
        found(text, "prd-12-billing").as_deref(),
        Some("PRD-12: Billing")
    );
    assert_eq!(
        offered(&hs, "prd-12"),
        "`#prd-12` begins 2 headings: `#prd-12-signup` (PRD-12: Signup), `#prd-12-billing` (PRD-12: Billing). Link one by its whole anchor."
    );
}

#[test]
fn a_heading_is_found_by_its_place_among_the_headings() {
    let text = "# Brief

## Launch

### Launch
";
    assert_eq!(heading_index(text, "launch-1"), Some(2));
    assert_eq!(heading_index(text, "launch"), Some(1));
    assert_eq!(heading_index(text, "gone"), None);
}
