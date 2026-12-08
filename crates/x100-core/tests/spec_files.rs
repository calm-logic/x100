use x100_core::spec::{SpecLink, find, headings, nearest, under};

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
