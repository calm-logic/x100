mod common;

use std::path::Path;
use std::time::Duration;

use common::open::{Open, settled};
use common::*;
use gpui::{Bounds, Entity, Modifiers, MouseButton, Pixels, VisualTestContext, point, px, size};
use serde_json::{Value, json};
use x100_app::agents::{RunView, ThreadPane};
use x100_app::found::FileTarget;
use x100_app::tabs;
use x100_app::viewer::FileView;
use x100_core::run::Lease;
use x100_core::thread::{InputKind, ItemBody, NewThreadItem, ThreadKey};
use x100_proto::FileFrom;

fn png(path: &Path, size: (u32, u32)) {
    image::RgbImage::from_fn(size.0, size.1, |x, y| {
        image::Rgb(if x == 0 || x == size.0 - 1 || y == 0 || y == size.1 - 1 {
            [220, 240, 255]
        } else {
            [20, 120, 190]
        })
    })
    .save(path)
    .unwrap();
}

fn fixture() -> (Open, ThreadKey) {
    let mut o = settled();
    let p = o.state();
    let project = p.project().unwrap();
    let dir = project.code_dir.clone().unwrap();
    let key = ThreadKey::run(project.lead, p.latest_run(project.lead).unwrap().run.id);
    png(&dir.join("read-wide.png"), (860, 430));
    png(&dir.join("read-tall.png"), (300, 450));
    commit_files(
        &dir,
        &[
            ("inline-guide.txt", "Action preview fixture\n"),
            ("failed.txt", "This exists but its read failed\n"),
            ("pending.txt", "This exists but its read is pending\n"),
            ("skipped.txt", "This exists but its read was skipped\n"),
            ("listed.txt", "This exists but was listed\n"),
            ("printed.txt", "This exists but only its name was printed\n"),
        ],
        "Add files to preview from tool reads",
    );
    let run_dir = x100_store::Git::new(dir.clone()).run_worktree_path(key.agent, key.run);
    std::fs::create_dir_all(&run_dir).unwrap();
    std::fs::write(run_dir.join("inline-guide.txt"), "The run's copy.").unwrap();
    let upload = o
        .run
        .rt
        .block_on(o.client.upload_file(
            o.project,
            "attached.txt",
            "text/plain",
            b"Stored attachment\n".to_vec(),
        ))
        .unwrap();
    let mut bodies = vec![
        ItemBody::Text {
            text: "I inspected the local files.".into(),
        },
        ItemBody::Input {
            kind: InputKind::Delivery,
            text: "Inspect the files.".into(),
            inbox: vec![],
        },
    ];
    let mut call = |name: &str, input: Value, result: Option<(&str, bool)>| {
        let call = format!("inline-{}", bodies.len());
        bodies.push(ItemBody::ToolCall {
            call: call.clone(),
            name: name.into(),
            input,
        });
        if let Some((output, is_error)) = result {
            bodies.push(ItemBody::ToolResult {
                call,
                output: output.into(),
                is_error,
            });
        }
    };
    let ok = Some(("", false));
    call(
        "Read",
        json!({ "file_path": dir.join("read-wide.png") }),
        ok,
    );
    call(
        "view_image",
        json!({ "path": dir.join("./read-wide.png") }),
        ok,
    );
    call("view_image", json!({ "path": "read-tall.png" }), ok);
    call(
        "view_file",
        json!({ "AbsolutePath": dir.join("inline-guide.txt") }),
        ok,
    );
    let agent_read = json!(x100_core::tool::ToolCall::ReadFile { file: upload.id });
    call("mcp__x100__read_file", agent_read["read_file"].clone(), ok);
    call("mcp_x100_read_file", agent_read["read_file"].clone(), ok);
    call(
        "Read",
        json!({ "file_path": "failed.txt" }),
        Some(("read failed", true)),
    );
    call("Read", json!({ "file_path": "pending.txt" }), None);
    call(
        "Read",
        json!({ "file_path": "skipped.txt" }),
        Some((r#"{"type":"file_unchanged"}"#, false)),
    );
    call("list_directory", json!({ "path": "listed.txt" }), ok);
    call(
        "Bash",
        json!({ "command": "printf printed.txt" }),
        Some(("printed.txt", false)),
    );
    call("Read", json!({ "file_path": ".env.local" }), ok);
    call(
        "read_file",
        json!({ "path": "https://example.org/read-wide.png" }),
        ok,
    );
    bodies.push(ItemBody::Text {
        text: "See [the guide](inline-guide.txt).".into(),
    });
    seed(&mut o, &key, bodies);
    (o, key)
}

fn seed(o: &mut Open, key: &ThreadKey, bodies: Vec<ItemBody>) {
    let at = START + Duration::from_secs(3600);
    let rows = bodies
        .into_iter()
        .enumerate()
        .map(|(i, body)| {
            NewThreadItem::for_run(
                key,
                Lease::first(key.run),
                key.run,
                format!("action-file-test-{i}"),
                at,
                body,
            )
        })
        .collect();
    o.vcx.update(|window, _| window.remove_window());
    o.run.seed_thread(o.project, at, rows);
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
}

#[test]
fn closing_a_command_group_hides_its_diffs_with_or_without_an_input() {
    let mut o = settled();
    let p = o.state();
    let agent = p.project().unwrap().lead;
    let key = ThreadKey::run(agent, p.latest_run(agent).unwrap().run.id);
    let message = |s: &str| ItemBody::Text { text: s.into() };
    let change = |path: &str| ItemBody::FileChange {
        call: path.into(),
        changes: json!([{ "path": path, "diff": "@@ -1 +1 @@\n-old\n+new" }]),
        status: Some("completed".into()),
        is_error: false,
    };
    seed(
        &mut o,
        &key,
        vec![
            message("Starting edits."),
            ItemBody::Input {
                kind: InputKind::Delivery,
                text: "Update the game.".into(),
                inbox: vec![],
            },
            change("game.js"),
            message("Updated the game."),
            change("style.css"),
            message("Updated the styles."),
        ],
    );
    let pane = o.chat_pane();
    for (kind, path) in [("fold", "game.js"), ("work", "style.css")] {
        let summary = |vcx: &VisualTestContext| {
            pane.read_with(vcx, |pane, cx| {
                pane.items_shown(cx)
                    .iter()
                    .rposition(|s| s.kind == kind && s.text == "Changed 1 file and ran 1 command")
            })
        };
        pump_until(&mut o.vcx, "the edit summary is drawn", |vcx| {
            summary(vcx).is_some()
        });
        let header = leak(format!("{kind}-{}", summary(&o.vcx).unwrap()));
        let edit = leak(format!("edit-{path}"));
        assert!(bounds(&mut o.vcx, edit).is_none(), "{path} starts hidden");
        click(&mut o.vcx, header);
        assert!(bounds(&mut o.vcx, edit).is_some(), "{path} opens");
        click(&mut o.vcx, header);
        assert!(bounds(&mut o.vcx, edit).is_none(), "{path} closes");
    }
}

fn fold(vcx: &mut VisualTestContext, pane: &Entity<ThreadPane>) -> usize {
    let index = |vcx: &mut VisualTestContext| {
        vcx.read(|cx| {
            pane.read(cx).items_shown(cx).iter().rposition(|row| {
                row.kind == "fold" && row.text.contains("commands") && !row.text.contains("failed")
            })
        })
    };
    pump_until(vcx, "the file reads are folded", |vcx| index(vcx).is_some());
    let i = index(vcx).unwrap();
    assert!(vcx.read(|cx| pane.read(cx).items_shown(cx)[i].open.is_empty()));
    i
}

fn selector(kind: &str, host: &str, fold: usize, file: usize) -> &'static str {
    leak(format!("read-{kind}-{host}-{fold}-{file}"))
}

fn drag_chat(vcx: &mut VisualTestContext, x: f32) {
    let start = bounds(vcx, "chat-resize-handle").unwrap().center();
    let end = point(px(x), start.y);
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    pump(vcx);
}

fn ratio(b: Bounds<Pixels>, expected: f32) {
    assert!(
        (f32::from(b.size.width) - expected * f32::from(b.size.height)).abs() < 3.,
        "{b:?}"
    );
}

#[test]
fn collapsed_reads_wrap_in_lead_chat_and_open_the_file_and_image_views() {
    let (mut o, key) = fixture();
    o.vcx.simulate_resize(size(px(1500.), px(1050.)));
    pump_until(&mut o.vcx, "the split chat is drawn", |vcx| {
        bounds(vcx, "chat-resize-handle").is_some()
    });
    drag_chat(&mut o.vcx, 1500.);
    let pane = o.chat_pane();
    let i = fold(&mut o.vcx, &pane);
    let wide = selector("image", "chat", i, 0);
    let tall = selector("image", "chat", i, 1);
    let guide = selector("file", "chat", i, 2);
    let attachment = selector("file", "chat", i, 3);
    pump_until(
        &mut o.vcx,
        "the previews and links are drawn under the folded summary",
        |vcx| {
            [wide, tall, guide, attachment]
                .into_iter()
                .all(|s| bounds(vcx, s).is_some())
        },
    );
    assert!(bounds(&mut o.vcx, leak(format!("fold-failed-{i}"))).is_none());
    let summary = leak(format!("fold-{i}"));
    let wide_open = bounds(&mut o.vcx, wide).unwrap();
    let tall_open = bounds(&mut o.vcx, tall).unwrap();
    assert!(wide_open.top() >= bounds(&mut o.vcx, summary).unwrap().bottom());
    assert_eq!(wide_open.top(), tall_open.top());
    ratio(wide_open, 2.);
    ratio(tall_open, 2. / 3.);
    for file in 4..12 {
        for kind in ["file", "image"] {
            assert!(bounds(&mut o.vcx, selector(kind, "chat", i, file)).is_none());
        }
    }
    click(&mut o.vcx, summary);
    let work = o.vcx.read(|cx| {
        pane.read(cx)
            .items_shown(cx)
            .iter()
            .enumerate()
            .skip(i + 1)
            .find(|(_, row)| row.kind == "work")
            .unwrap()
            .0
    });
    assert!(bounds(&mut o.vcx, wide).is_some());
    assert!(bounds(&mut o.vcx, selector("image", "chat", work, 0)).is_none());
    click(&mut o.vcx, summary);

    drag_chat(&mut o.vcx, 0.);
    let wide_narrow = bounds(&mut o.vcx, wide).unwrap();
    let tall_narrow = bounds(&mut o.vcx, tall).unwrap();
    assert!(wide_narrow.size.width < wide_open.size.width);
    assert!(tall_narrow.top() >= wide_narrow.bottom());
    ratio(wide_narrow, 2.);
    ratio(tall_narrow, 2. / 3.);
    let chat = bounds(&mut o.vcx, "chat-panel").unwrap();
    for s in [wide, tall, guide, attachment] {
        let b = bounds(&mut o.vcx, s).unwrap();
        assert!(b.left() >= chat.left() && b.right() <= chat.right());
    }
    click(&mut o.vcx, tall);
    pump_until(&mut o.vcx, "the image opens in the lightbox", |vcx| {
        bounds(vcx, "lightbox-image").is_some()
    });
    let original = x100_app::zoom::level();
    for zoom in [1.5, 2., original] {
        o.vcx.update(|_, cx| x100_app::zoom::set(cx, zoom));
        pump(&mut o.vcx);
        let image = bounds(&mut o.vcx, "lightbox-image").unwrap();
        let center = bounds(&mut o.vcx, "lightbox").unwrap().center();
        assert!(
            (image.center().x - center.x).abs() <= px(1.)
                && (image.center().y - center.y).abs() <= px(1.),
            "at {zoom}: {image:?} around {center:?}"
        );
        assert_eq!(image.size, size(px(300.), px(450.)));
    }
    let session = o
        .vcx
        .read(|cx| o.window.read(cx).unwrap().session().clone());
    assert_eq!(
        o.vcx
            .read(|cx| session.read(cx).lightbox().unwrap().read(cx).count()),
        2
    );
    press(&mut o.vcx, "escape");
    click(&mut o.vcx, guide);
    let view = o.view::<FileView>();
    pump_until(&mut o.vcx, "the selected file is read in its tab", |vcx| {
        vcx.read(|cx| view.read(cx).loaded().is_some())
    });
    o.vcx.read(|cx| {
        let view = view.read(cx);
        let FileTarget::Repo { found, .. } = view.target() else {
            panic!("expected a repo file")
        };
        assert_eq!(found.path, "inline-guide.txt");
        assert_eq!(found.from, FileFrom::Main);
        assert_eq!(view.loaded().unwrap().data, b"Action preview fixture\n");
    });

    drag_chat(&mut o.vcx, 750.);
    let origin = FileFrom::Run {
        agent: key.agent,
        run: key.run,
    };
    o.follow(tabs::Open::Run(key));
    pump_until(&mut o.vcx, "the run pane is drawn", |vcx| {
        bounds(vcx, "thread-list-run").is_some()
    });
    let run_view = o.view::<RunView>();
    let pane = o.vcx.read(|cx| run_view.read(cx).pane().clone());
    let i = fold(&mut o.vcx, &pane);
    let wide = selector("image", "run", i, 0);
    let attachment = selector("file", "run", i, 3);
    pump_until(
        &mut o.vcx,
        "the same read previews are drawn in the folded run",
        |vcx| bounds(vcx, wide).is_some() && bounds(vcx, attachment).is_some(),
    );
    pump_until(
        &mut o.vcx,
        "the run message links to its own copy of the guide",
        |vcx| {
            vcx.read(|cx| {
            let pane = pane.read(cx);
            pane.item_keys().iter().filter_map(|k| pane.markdown_of(k))
                .flat_map(|md| md.path_refs())
                .filter_map(|id| session.read(cx).file_target(id))
                .any(|target| matches!(target, FileTarget::Repo {found, ..} if found.path == "inline-guide.txt" && found.from == origin))
        })
        },
    );
    click(&mut o.vcx, attachment);
    let view = o.view::<FileView>();
    pump_until(&mut o.vcx, "the attachment opens in its file tab", |vcx| {
        vcx.read(|cx| view.read(cx).loaded().is_some())
    });
    assert_eq!(
        o.vcx
            .read(|cx| view.read(cx).loaded().unwrap().data.clone()),
        b"Stored attachment\n"
    );
}
