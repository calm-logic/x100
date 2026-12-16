mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::open::{Open, settled};
use common::{START, bounds, click, commit_files, press, pump_until};
use gpui::{Entity, VisualTestContext, px, size};
use serde_json::json;
use x100_app::found::FileTarget;
use x100_app::lightbox::Lightbox;
use x100_app::session::Session;
use x100_app::tabs;
use x100_core::run::Lease;
use x100_core::thread::{ItemBody, NewThreadItem, ThreadKey};
use x100_proto::{FileFrom, FoundPath};

const TILE: &str = "read-image-run-0-0";

fn fixture(file: &str) -> (Open, ThreadKey, PathBuf, Entity<Session>) {
    let mut o = settled();
    let state = o.state();
    let project = state.project().unwrap();
    let key = ThreadKey::run(project.lead, state.latest_run(project.lead).unwrap().run.id);
    let dir = project.code_dir.clone().unwrap();
    let at = START + Duration::from_secs(3600);
    let mut rows = Vec::new();
    for child in ["first", "second", "third"] {
        let thread = key.child(child);
        for (i, body) in [
            ItemBody::Thinking {
                text: "Inspect the image".into(),
            },
            ItemBody::ToolCall {
                call: child.into(),
                name: "view_image".into(),
                input: json!({"path": file}),
            },
            ItemBody::ToolResult {
                call: child.into(),
                output: String::new(),
                is_error: false,
            },
        ]
        .into_iter()
        .enumerate()
        {
            rows.push(NewThreadItem::for_run(
                &thread,
                Lease::first(key.run),
                key.run,
                format!("{child}-{i}"),
                at,
                body,
            ));
        }
    }
    rows.push(NewThreadItem::for_run(
        &key.child("link"),
        Lease::first(key.run),
        key.run,
        "linked",
        at,
        ItemBody::Text {
            text: format!("Open [the screenshot]({file})"),
        },
    ));
    o.vcx.update(|window, _| window.remove_window());
    o.run.seed_thread(o.project, at, rows);
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    o.vcx.simulate_resize(size(px(1500.), px(1000.)));
    pump_until(&mut o.vcx, "the project opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    let session = o
        .vcx
        .read(|cx| o.window.read(cx).unwrap().session().clone());
    (o, key, dir, session)
}

fn gif(path: &Path, width: u32, height: u32) -> Arc<gpui::Image> {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for red in [0, 255] {
            let pixels = image::RgbaImage::from_pixel(width, height, image::Rgba([red, 0, 0, 255]));
            encoder.encode_frame(image::Frame::new(pixels)).unwrap();
        }
    }
    std::fs::write(path, &bytes).unwrap();
    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Gif, bytes))
}

fn paint_animation(vcx: &mut VisualTestContext, gif: &Arc<gpui::Image>) -> Arc<gpui::RenderImage> {
    use gpui::{Styled, canvas, point};
    let mut decoded = None;
    pump_until(vcx, "the GIF is decoded", |vcx| {
        decoded = vcx.update(|window, cx| gif.clone().get_render_image(window, cx));
        decoded.is_some()
    });
    let animation = decoded.unwrap();
    assert_eq!(animation.frame_count(), 2);
    let frames = animation.clone();
    vcx.draw(
        point(px(0.), px(0.)),
        size(px(32.), px(32.)).map(gpui::AvailableSpace::Definite),
        |_, _| {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for i in 0..frames.frame_count() {
                        window
                            .paint_image(
                                bounds,
                                bounds,
                                Default::default(),
                                frames.clone(),
                                i,
                                false,
                            )
                            .unwrap();
                    }
                },
            )
            .size(px(32.))
        },
    );
    assert!(vcx.update(|window, _| window.has_image_atlas_entry(&animation)));
    animation
}

fn png(path: &Path, width: u32, height: u32) {
    image::RgbImage::new(width, height).save(path).unwrap();
}

fn full_size(vcx: &mut VisualTestContext, lb: &Entity<Lightbox>, width: f32, height: f32) {
    pump_until(vcx, "the selected full image is ready", |vcx| {
        vcx.read(|cx| {
            let lb = lb.read(cx);
            !lb.is_loading()
                && lb.error().is_none()
                && lb.frame().is_some_and(|f| f.image == size(width, height))
        })
    });
}

fn open_tile(o: &mut Open, session: &Entity<Session>) -> Entity<Lightbox> {
    pump_until(&mut o.vcx, "the read has a thumbnail", |vcx| {
        bounds(vcx, TILE).is_some()
    });
    click(&mut o.vcx, TILE);
    o.vcx.read(|cx| session.read(cx).lightbox().unwrap())
}

#[test]
fn sibling_reads_refresh_a_run_image_in_the_open_lightbox_after_a_failed_refresh() {
    let (mut o, key, dir, session) = fixture("shot.gif");
    let worktree = x100_store::Git::new(dir).run_worktree_path(key.agent, key.run);
    std::fs::create_dir_all(&worktree).unwrap();
    let path = worktree.join("shot.gif");
    let target = FileTarget::Repo {
        project: o.project,
        found: FoundPath {
            path: "shot.gif".into(),
            from: FileFrom::Run {
                agent: key.agent,
                run: key.run,
            },
        },
        at: None,
        picked: false,
    };
    let original = gif(&path, 160, 80);
    o.follow(tabs::Open::Run(key.child("first")));
    let lb = open_tile(&mut o, &session);
    full_size(&mut o.vcx, &lb, 160., 80.);
    assert!(o.vcx.read(|cx| original.is_asset_cached(cx)));
    let animation = paint_animation(&mut o.vcx, &original);
    let first = bounds(&mut o.vcx, TILE).unwrap().size;
    assert!(first.width > first.height);

    std::fs::write(&path, b"unfinished").unwrap();
    o.follow(tabs::Open::Run(key.child("second")));
    pump_until(&mut o.vcx, "the second read fails to decode", |vcx| {
        vcx.read(|cx| session.read(cx).thumbnail_failed(&target))
    });
    assert_eq!(bounds(&mut o.vcx, TILE).unwrap().size, first);
    full_size(&mut o.vcx, &lb, 160., 80.);

    let replacement = gif(&path, 80, 160);
    o.follow(tabs::Open::Run(key.child("third")));
    full_size(&mut o.vcx, &lb, 80., 160.);
    assert!(!o.vcx.read(|cx| session.read(cx).thumbnail_failed(&target)));
    assert!(!o.vcx.read(|cx| original.is_asset_cached(cx)));
    assert!(o.vcx.read(|cx| replacement.is_asset_cached(cx)));
    assert!(
        !o.vcx
            .update(|window, _| window.has_image_atlas_entry(&animation))
    );
    let last = bounds(&mut o.vcx, TILE).unwrap().size;
    assert!(last.height > last.width);
    assert_eq!(
        o.vcx
            .read(|cx| session.read(cx).lightbox().unwrap().entity_id()),
        lb.entity_id()
    );
    let animation = paint_animation(&mut o.vcx, &replacement);
    click(&mut o.vcx, "lightbox-close");
    assert!(
        !o.vcx
            .update(|window, _| window.has_image_atlas_entry(&animation))
    );
    assert!(!o.vcx.read(|cx| replacement.is_asset_cached(cx)));
}

#[test]
fn a_replaced_file_cannot_silently_replace_the_clicked_image_and_the_retry_works() {
    let (mut o, key, dir, session) = fixture("shot.png");
    let path = dir.join("shot.png");
    png(&path, 800, 400);
    commit_files(&dir, &[], "First screenshot");
    o.follow(tabs::Open::Run(key.child("first")));
    pump_until(&mut o.vcx, "the first screenshot is visible", |vcx| {
        bounds(vcx, TILE).is_some()
    });
    png(&path, 400, 800);
    commit_files(&dir, &[], "Rewrite the screenshot");
    let lb = open_tile(&mut o, &session);
    pump_until(&mut o.vcx, "the lightbox explains the change", |vcx| {
        bounds(vcx, "lightbox-retry").is_some()
            && vcx.read(|cx| lb.read(cx).error().is_some_and(|e| e.contains("changed")))
    });
    assert_eq!(
        o.vcx.read(|cx| lb.read(cx).frame().unwrap().image),
        size(800., 400.)
    );
    std::fs::write(&path, b"not a picture").unwrap();
    commit_files(&dir, &[], "Break the screenshot");
    click(&mut o.vcx, "lightbox-retry");
    pump_until(&mut o.vcx, "the retry reports its own failure", |vcx| {
        bounds(vcx, "lightbox-retry").is_some()
            && vcx.read(|cx| {
                lb.read(cx)
                    .error()
                    .is_some_and(|e| !e.is_empty() && !e.contains("changed"))
            })
    });
    png(&path, 400, 800);
    commit_files(&dir, &[], "Repair the screenshot");
    click(&mut o.vcx, "lightbox-retry");
    full_size(&mut o.vcx, &lb, 400., 800.);
    assert!(bounds(&mut o.vcx, "lightbox-retry").is_none());
    press(&mut o.vcx, "escape");
    let tile = bounds(&mut o.vcx, TILE).unwrap();
    assert!(tile.size.height > tile.size.width);
    png(&path, 800, 400);
    commit_files(&dir, &[], "Restore the first screenshot");
    let lb = open_tile(&mut o, &session);
    pump_until(
        &mut o.vcx,
        "the earlier version also requires retry",
        |vcx| bounds(vcx, "lightbox-retry").is_some(),
    );
    click(&mut o.vcx, "lightbox-retry");
    full_size(&mut o.vcx, &lb, 800., 400.);
    assert!(bounds(&mut o.vcx, "lightbox-retry").is_none());
    press(&mut o.vcx, "escape");

    o.run.daemon.stop();
    pump_until(&mut o.vcx, "the daemon is offline", |vcx| {
        bounds(vcx, "connection-notice").is_some()
    });
    let lb = open_tile(&mut o, &session);
    pump_until(&mut o.vcx, "the lightbox reports the failed fetch", |vcx| {
        bounds(vcx, "lightbox-retry").is_some()
    });
    o.run.daemon.restart(START + Duration::from_secs(3600));
    full_size(&mut o.vcx, &lb, 800., 400.);
    assert!(bounds(&mut o.vcx, "lightbox-retry").is_none());
}

#[test]
fn a_failed_message_thumbnail_still_opens_the_file() {
    let (mut o, key, dir, session) = fixture("shot.png");
    let path = dir.join("shot.png");
    std::fs::write(&path, b"unfinished").unwrap();
    commit_files(&dir, &[], "An incomplete screenshot");
    o.follow(tabs::Open::Run(key.child("link")));
    let fallback = "thumb-text:linked-0-failed";
    pump_until(
        &mut o.vcx,
        "a failed preview offers to open the image",
        |vcx| bounds(vcx, fallback).is_some(),
    );
    png(&path, 800, 400);
    commit_files(&dir, &[], "Complete the screenshot");
    click(&mut o.vcx, fallback);
    let lb = o.vcx.read(|cx| session.read(cx).lightbox().unwrap());
    full_size(&mut o.vcx, &lb, 800., 400.);
}
