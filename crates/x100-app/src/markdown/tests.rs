use super::*;

fn texts(md: &Markdown) -> Vec<String> {
    md.blocks()
        .iter()
        .map(|b| match b {
            Block::Heading(n, i) => format!("h{n} {}", i.text),
            Block::Paragraph(i) => format!("p {}", i.text),
            Block::Item {
                depth,
                marker,
                body,
            } => format!("{depth}{marker} {}", body.text),
            Block::Code(t) => format!("code {t}"),
            Block::Table { head, rows } => format!("table {}x{}", head.len(), rows.len()),
            Block::Quote(i) => format!("> {}", i.text),
            Block::Rule => "---".into(),
        })
        .collect()
}

#[test]
fn nested_lists_keep_their_depth_and_numbers() {
    let md = Markdown::parse("1. one\n   - inner **bold**\n2. two\n\n> said\n\n---\n");
    assert_eq!(
        texts(&md),
        ["01. one", "1• inner bold", "02. two", "> said", "---"]
    );
}

#[test]
fn nested_styles_are_merged_not_overlapped() {
    let md = Markdown::parse("**bold *both* bold** [link](https://x100.dev) `code`");
    let Block::Paragraph(p) = &md.blocks()[0] else {
        panic!("a paragraph");
    };
    let flat = flatten(&p.highlights);
    assert!(flat.windows(2).all(|w| w[0].0.end <= w[1].0.start));
    let both = p.text.find("both").unwrap();
    let style = flat.iter().find(|(r, _)| r.start == both).unwrap().1;
    assert_eq!(style.font_weight, Some(FontWeight::BOLD));
    assert_eq!(style.font_style, Some(FontStyle::Italic));
    assert_eq!(p.links.len(), 1);
}

#[test]
fn file_paths_that_resolve_become_links_with_their_line_and_others_stay_text() {
    let asked = std::cell::RefCell::new(Vec::new());
    let file = |link: &FileLink| -> Option<Ref> {
        asked.borrow_mut().push((link.path.clone(), link.line));
        match link.path.as_str() {
            "src/main.rs" => Some(Ref::Path(link.line.unwrap_or(0))),
            "docs/guide.md" => Some(Ref::Path(100)),
            _ => None,
        }
    };
    let md = Markdown::parse_linking(
        "See [the guide](docs/guide.md#L4), src/main.rs:12 and `src/main.rs:3:9`; \
         src/gone.rs is not there and [x100](https://x100.dev) is a site, \
         [a spec](specs/gone.md:1), [a program](calc.exe), [a share](//host/x.exe), \
         [a drive](C:/x.exe) and [a file](file:///C:/x.exe) are none.",
        &|_| None,
        &file,
        &|_| None,
    );
    let Block::Paragraph(p) = &md.blocks()[0] else {
        panic!("a paragraph")
    };
    let linked: Vec<_> = p
        .links
        .iter()
        .map(|(r, l)| (&p.text[r.clone()], l.clone()))
        .collect();
    assert_eq!(
        linked,
        [
            ("the guide", Link::Ref(Ref::Path(100))),
            ("src/main.rs:12", Link::Ref(Ref::Path(12))),
            ("src/main.rs:3:9", Link::Ref(Ref::Path(3))),
            ("x100", Link::Url("https://x100.dev".into())),
        ]
    );
    assert!(p.text.contains("src/gone.rs is not there"));
    assert!(
        p.text
            .ends_with("a spec, a program, a share, a drive and a file are none.")
    );
    assert!(
        asked.borrow().contains(&("src/gone.rs".into(), None)),
        "a path that does not resolve was asked about and stays text"
    );
    let plain = Markdown::parse("src/main.rs:12");
    let Block::Paragraph(p) = &plain.blocks()[0] else {
        panic!("a paragraph")
    };
    assert!(p.links.is_empty(), "without a finder nothing is a link");
}

#[test]
fn task_and_agent_ids_are_put_by_name_as_links() {
    let task: TaskId = "tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3E".parse().unwrap();
    let agent: AgentId = "agt_01JC6Q4ZB0Q1V7XK4N5W1D8M3F".parse().unwrap();
    let name = |r: Ref| -> Option<Named> {
        let name = match r {
            Ref::Task(t) if t == task => "Fix the login",
            Ref::Agent(a) if a == agent => "Tech lead",
            _ => return None,
        };
        Some(Named {
            name: name.into(),
            color: theme::link().into(),
            link: true,
        })
    };
    let md = Markdown::parse_naming(
        "Gave tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3E to `agt_01JC6Q4ZB0Q1V7XK4N5W1D8M3F`; \
         tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3G is unknown and xtsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3E is no id.",
        &name,
    );
    let Block::Paragraph(p) = &md.blocks()[0] else {
        panic!("a paragraph")
    };
    assert_eq!(
        p.text,
        "Gave Fix the login to Tech lead; tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3G is unknown and \
         xtsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3E is no id."
    );
    let linked: Vec<_> = p
        .links
        .iter()
        .map(|(r, l)| (&p.text[r.clone()], l.clone()))
        .collect();
    assert_eq!(
        linked,
        [
            ("Fix the login", Link::Ref(Ref::Task(task))),
            ("Tech lead", Link::Ref(Ref::Agent(agent))),
        ]
    );
}

#[test]
fn every_kind_of_id_a_comment_names_is_put_by_name_as_a_link() {
    let id = |prefix: &str, last: char| format!("{prefix}_01JC6Q4ZB0Q1V7XK4N5W1D8M3{last}");
    let (task, agent, comment, message, file, evidence) = (
        id("tsk", 'A'),
        id("agt", 'B'),
        id("cmt", 'C'),
        id("msg", 'D'),
        id("fil", 'F'),
        id("evi", 'G'),
    );
    let name = |r: Ref| -> Option<Named> {
        let name = match r {
            Ref::Preview => "Preview",
            Ref::Task(_) => "T-004 Fix the login",
            Ref::Agent(_) => "Tech",
            Ref::Comment(_) => "comment by Tech",
            Ref::Message(_) => "the project lead's message",
            Ref::File(_) => "sketch.png",
            Ref::Evidence(_) => "Screenshot evidence",
            Ref::Run(_) => "Build the waitlist",
            Ref::Path(_) | Ref::Commit(_) | Ref::Skill(_) | Ref::Event(_) => return None,
        };
        Some(Named {
            name: name.into(),
            color: theme::link().into(),
            link: true,
        })
    };
    let unknown = id("tsk", 'Z');
    let source = format!(
        "@{agent} see {comment} on {task}, answering {message}. \
         {file} and {evidence} show it. {unknown} is gone, `{task}` alone is a link, and \
         `cargo test {task}` is code."
    );
    let known = |r: Ref| match r {
        Ref::Task(t) if t.to_string() == unknown => None,
        r => name(r),
    };
    let md = Markdown::parse_naming(&source, &known);
    let Block::Paragraph(p) = &md.blocks()[0] else {
        panic!("a paragraph")
    };
    assert_eq!(
        p.text,
        format!(
            "@Tech see comment by Tech on T-004 Fix the login, answering the project lead's message. \
             sketch.png and Screenshot evidence show it. \
             {unknown} is gone, T-004 Fix the login alone is a link, and cargo test {task} is \
             code."
        ),
        "each id by its name, an @ mention as @ and the name, an unknown id and an id inside \
         code as written"
    );
    let marked = decorated(p);
    assert_eq!(marked.icons.len(), 7);
    assert_eq!(
        marked
            .icons
            .iter()
            .map(|(_, paths)| *paths)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        6
    );
    for (range, (original, _)) in marked.ranges.iter().zip(&p.links) {
        assert_eq!(
            marked.text[range.clone()].strip_prefix(ICON_SPACE),
            Some(&p.text[original.clone()])
        );
    }
    let linked: Vec<_> = p
        .links
        .iter()
        .map(|(r, l)| (&p.text[r.clone()], l.clone()))
        .collect();
    let of = |s: &str| Link::Ref(Ref::of(s).expect("an id"));
    assert_eq!(
        linked,
        [
            ("Tech", of(&agent)),
            ("comment by Tech", of(&comment)),
            ("T-004 Fix the login", of(&task)),
            ("the project lead's message", of(&message)),
            ("sketch.png", of(&file)),
            ("Screenshot evidence", of(&evidence)),
            ("T-004 Fix the login", of(&task)),
        ],
        "the unknown id and the code are no links"
    );
    let code = p.text.find("cargo test").unwrap();
    assert!(
        flatten(&p.highlights)
            .iter()
            .any(|(r, h)| r.start == code && h.background_color.is_some()),
        "an id among other code is drawn as code"
    );
}

#[test]
fn a_run_id_is_put_by_its_name_as_a_link_to_that_run() {
    let run = "run_01JC6Q4ZB0Q1V7XK4N5W1D8M3H";
    let name = |r: Ref| -> Option<Named> {
        matches!(r, Ref::Run(_)).then(|| Named {
            name: "Build the waitlist".into(),
            color: theme::link().into(),
            link: true,
        })
    };
    let md = Markdown::parse_naming(&format!("See {run} for it."), &name);
    let Block::Paragraph(p) = &md.blocks()[0] else {
        panic!("a paragraph")
    };
    assert_eq!(p.text, "See Build the waitlist for it.");
    assert_eq!(
        p.links,
        [(4..22, Link::Ref(Ref::Run(run.parse().unwrap())))]
    );
}

#[test]
fn a_name_that_is_no_link_is_named_without_a_link() {
    let agent = "agt_01JC6Q4ZB0Q1V7XK4N5W1D8M3F";
    let name = |_: Ref| -> Option<Named> {
        Some(Named {
            name: "Tech".into(),
            color: theme::text().into(),
            link: false,
        })
    };
    let md = Markdown::parse_naming(&format!("Ask {agent} first."), &name);
    let Block::Paragraph(p) = &md.blocks()[0] else {
        panic!("a paragraph")
    };
    assert_eq!(p.text, "Ask Tech first.");
    assert!(p.links.is_empty());
}

#[test]
fn tables_and_code() {
    let md = Markdown::parse("| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn x() {}\n```\n");
    assert_eq!(texts(&md), ["table 2x1", "code fn x() {}"]);
}

fn one_paragraph(md: &Markdown) -> &Inline {
    let Block::Paragraph(p) = &md.blocks()[0] else {
        panic!("a paragraph")
    };
    p
}

fn style_of(p: &Inline, words: &str) -> HighlightStyle {
    let at = p.text.find(words).expect("the words");
    flatten(&p.highlights)
        .into_iter()
        .find(|(r, _)| r.contains(&at))
        .map_or(HighlightStyle::default(), |(_, h)| h)
}

#[test]
fn only_a_link_has_a_colour_and_code_is_the_texts_own_on_a_raised_ground() {
    let file = |link: &FileLink| (link.path == "src/main.rs").then_some(Ref::Path(1));
    let md = Markdown::parse_linking(
        "Run `cargo test` in **the crate**, see `src/main.rs` and [x100](https://x100.dev).",
        &|_| None,
        &file,
        &|_| None,
    );
    let p = one_paragraph(&md);
    let (link, ground) = (theme::link().into(), theme::raised().into());
    for (words, colour, background) in [
        ("Run", None, None),
        ("cargo test", None, Some(ground)),
        ("the crate", None, None),
        ("src/main.rs", Some(link), Some(ground)),
        ("x100", Some(link), None),
    ] {
        let style = style_of(p, words);
        assert_eq!(style.color, colour, "{words}");
        assert_eq!(style.background_color, background, "{words}");
    }
}

#[test]
fn preview_links_match_only_the_whole_token_and_leave_urls_alone() {
    let p = x100_core::fold::ProjectState::default();
    let md = Markdown::parse_naming(
        "Open xlk_preview, or use `xlk_preview`. Keep myxlk_preview xlk_preview2 xlk_preview_a https://example.test/xlk_preview",
        &|r| crate::refs::named(&p, r),
    );
    let Block::Paragraph(line) = &md.blocks()[0] else {
        panic!("paragraph")
    };
    assert_eq!(
        line.text,
        "Open Preview, or use Preview. Keep myxlk_preview xlk_preview2 xlk_preview_a https://example.test/xlk_preview"
    );
    assert_eq!(line.links.len(), 3);
    assert_eq!(line.links[0].1, Link::Ref(Ref::Preview));
    assert_eq!(line.links[1].1, Link::Ref(Ref::Preview));
    assert_eq!(
        line.links[2].1,
        Link::Url("https://example.test/xlk_preview".into())
    );
}

#[test]
fn a_skill_an_event_and_a_commit_in_one_message_are_links_and_like_words_are_not() {
    let commit = |link: &FileLink| (link.path == "fb30d7e").then_some(Ref::Commit(1));
    let skill = |name: &str| {
        ["game-playtest", "design"]
            .contains(&name)
            .then_some(Ref::Skill(0))
    };
    let event = |r: Ref| match r {
        Ref::Event(seq) if seq.0 != 7 => Some(Named {
            name: format!("#{}", seq.0),
            color: theme::link().into(),
            link: true,
        }),
        _ => None,
    };
    let md = Markdown::parse_linking(
        "Added the project skill game-playtest, version 1, commit fb30d7e. A design for \
         read-only use. Prompted by #2727 and **#4391**, not #7. Also `design`.",
        &event,
        &commit,
        &skill,
    );
    let p = one_paragraph(&md);
    let links: Vec<_> = p
        .links
        .iter()
        .map(|(range, link)| (&p.text[range.clone()], link.clone()))
        .collect();
    assert_eq!(
        links,
        [
            ("game-playtest", Link::Ref(Ref::Skill(0))),
            ("fb30d7e", Link::Ref(Ref::Commit(1))),
            ("#2727", Link::Ref(Ref::Event(Seq(2727)))),
            ("#4391", Link::Ref(Ref::Event(Seq(4391)))),
            ("design", Link::Ref(Ref::Skill(0))),
        ]
    );
}
