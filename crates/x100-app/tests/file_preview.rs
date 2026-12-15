mod common;

use common::*;
use gpui::{Entity, Modifiers, VisualTestContext, WindowHandle, point, px};
use x100_app::found::FileTarget;
use x100_app::session::Session;
use x100_app::shell::Shell;
use x100_app::side::{Entry, SidePanel};
use x100_app::viewer::{Body, FileView};
use x100_client::Client;
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::Route;
use x100_core::repo_file::{CREDENTIAL_REFUSAL, FileKind};
use x100_proto::{FileFrom, FoundPath};

const MAIN_RS: &str = "fn main() {\n    let a = 1;\n    println!(\"{a}\");\n}\n";
const ROWS: &str =
    "name,note,count\n\"Ada, Countess\",\"first line\nsecond line\",3\nBob,plain,4\n";
const SAMPLE_PDF: &[u8] = include_bytes!("data/sample.pdf");

pub struct Open {
    pub run: Run,
    pub client: Client,
    pub project: ProjectId,
    pub message: MessageId,
    pub window: WindowHandle<Shell>,
    pub vcx: VisualTestContext,
}

fn png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::from_fn(2000, 1250, |x, y| {
        let edge = x < 24 || y < 24 || x > 1975 || y > 1225;
        image::Rgba(if edge {
            [255, 255, 255, 255]
        } else {
            [r, g, b, 255]
        })
    })
    .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
    .unwrap();
    out
}

fn gif() -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = image::codecs::gif::GifEncoder::new(&mut out);
    encoder
        .encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
            32,
            24,
            image::Rgba([40, 180, 120, 255]),
        )))
        .unwrap();
    drop(encoder);
    out
}

fn mp4_stub() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isommp41");
    out.extend_from_slice(&[0u8; 32]);
    out
}

pub const SAID: &str = "src/main.rs:3 prints it. The shots are docs/one.png and \
     docs/two.png; the rows are in data/rows.csv, the notes in docs/guide.md, the manual in \
     docs/manual.pdf, the page in web/index.html and the build in blob.bin. src/gone.rs is not \
     there.";

pub fn opened() -> Open {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    let dir = run.rt.block_on(code_dir(&client, project));
    for (path, bytes) in [
        ("docs/one.png", png(40, 120, 200)),
        ("docs/two.png", png(200, 90, 40)),
        ("docs/demo.gif", gif()),
        ("docs/demo.mp4", mp4_stub()),
        ("docs/manual.pdf", SAMPLE_PDF.to_vec()),
        ("blob.bin", vec![0, 1, 2, 3, 255, 254]),
    ] {
        std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.join(path), bytes).unwrap();
    }
    commit_files(
        &dir,
        &[
            ("src/main.rs", MAIN_RS),
            ("data/rows.csv", ROWS),
            (
                "docs/guide.md",
                "# Guide\n\nStart with **main**.\n\n- one\n- two\n",
            ),
            (
                "web/index.html",
                "<!doctype html><html><head><title>Fernleaf</title></head><body><h1>Fernleaf</h1></body></html>\n",
            ),
            ("web/.env", "KEY=never\n"),
        ],
        "Files to preview",
    );
    let lead = client.project(project).unwrap().project().unwrap().lead;
    let message = MessageId::from_u128(0x5ee);
    let sent = |id: u128, route: Route, body: &str| {
        x100_core::event::ProjectEvent::MessageSent(x100_core::message::Message {
            id: MessageId::from_u128(id),
            route,
            body: body.into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
        })
    };
    run.seed_events(
        project,
        START + std::time::Duration::from_secs(3600),
        vec![
            (
                x100_core::party::Actor::Builder,
                sent(0x5ed, Route::BuilderToLead, "Where is the entry point?"),
            ),
            (
                x100_core::party::Actor::Agent(lead),
                sent(0x5ee, Route::LeadToBuilder, SAID),
            ),
        ],
    );
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    let first = leak(format!("thumb-message:{message}-0"));
    let second = leak(format!("thumb-message:{message}-1"));
    pump_until(
        &mut vcx,
        "the message's links and thumbnails are drawn",
        |vcx| bounds(vcx, first).is_some() && bounds(vcx, second).is_some(),
    );
    Open {
        run,
        client,
        project,
        message,
        window,
        vcx,
    }
}

impl Open {
    pub fn side(&self) -> Entity<SidePanel> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .side
                .clone()
        })
    }

    pub fn session(&self) -> Entity<Session> {
        self.vcx
            .read(|cx| self.window.read(cx).unwrap().session().clone())
    }

    pub fn file(&self) -> Entity<FileView> {
        let side = self.side();
        self.vcx
            .read(|cx| side.read(cx).file())
            .expect("a file is shown beside the chat")
    }

    pub fn push_file(&mut self, path: &str) {
        let side = self.side();
        let target = FileTarget::Repo {
            project: self.project,
            found: FoundPath {
                path: path.into(),
                from: FileFrom::Main,
            },
            line: None,
        };
        side.update(&mut self.vcx, |s, cx| s.push(Entry::File(target), cx));
        pump(&mut self.vcx);
    }

    pub fn show(&mut self, path: &str) -> Entity<FileView> {
        self.push_file(path);
        let file = self.file();
        let drawn = file.clone();
        pump_until(&mut self.vcx, "the file is read", move |vcx| {
            vcx.read(|cx| {
                let f = drawn.read(cx);
                f.loaded().is_some() || f.refused().is_some()
            })
        });
        pump(&mut self.vcx);
        file
    }

    pub fn post(&self) -> &'static str {
        leak(format!("post-message:{}", self.message))
    }
}

#[test]
fn clicking_a_path_in_the_chat_opens_the_file_beside_it_at_the_line() {
    let mut o = opened();
    let post = o.post();
    let at = bounds(&mut o.vcx, post).unwrap();
    o.vcx.simulate_click(
        point(at.left() + px(6.), at.top() + px(8.)),
        Modifiers::none(),
    );
    pump(&mut o.vcx);
    let side = o.side();
    let stack = o.vcx.read(|cx| side.read(cx).stack());
    let [Entry::File(FileTarget::Repo { found, line, .. })] = stack.as_slice() else {
        panic!("one file is open beside the chat: {stack:?}");
    };
    assert_eq!(found.path, "src/main.rs");
    assert_eq!(*line, Some(3));
    pump_until(&mut o.vcx, "the file is drawn at its line", |vcx| {
        bounds(vcx, "text-line-3").is_some()
    });
    let file = o.file();
    o.vcx.read(|cx| {
        let f = file.read(cx);
        let loaded = f.loaded().unwrap();
        assert_eq!(
            (loaded.kind, loaded.data.as_slice()),
            (FileKind::Text, MAIN_RS.as_bytes())
        );
        assert!(loaded.origin.starts_with("main at "), "{}", loaded.origin);
        let Some(Body::Text(text)) = f.body() else {
            panic!("code is shown as text")
        };
        assert_eq!(text.read(cx).marked(), Some(2));
        assert_eq!(text.read(cx).line(2), Some("    println!(\"{a}\");"));
    });
    assert!(bounds(&mut o.vcx, "file-copy-path").is_some());
    assert!(bounds(&mut o.vcx, "file-show-folder").is_some());
    assert!(bounds(&mut o.vcx, "file-open-system").is_some());
    assert!(bounds(&mut o.vcx, "side-promote").is_none());
}

impl Open {
    fn say(&mut self, text: &str) -> MessageId {
        self.run
            .rt
            .block_on(self.client.send_chat(self.project, text, vec![], None))
            .unwrap()
    }

    fn click_start_of(&mut self, message: MessageId) -> Option<FileTarget> {
        let at = bounds(&mut self.vcx, leak(format!("post-message:{message}")))?;
        self.vcx.simulate_click(
            point(at.left() + px(6.), at.top() + px(8.)),
            Modifiers::none(),
        );
        pump(&mut self.vcx);
        let side = self.side();
        match self.vcx.read(|cx| side.read(cx).stack()).pop()? {
            Entry::File(target) => Some(target),
            _ => None,
        }
    }

    fn click_until_from(&mut self, message: MessageId, from: FileFrom) -> String {
        let mut opened = None;
        for _ in 0..400 {
            pump(&mut self.vcx);
            opened = self.click_start_of(message);
            if matches!(&opened, Some(FileTarget::Repo { found, .. }) if found.from == from) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let Some(FileTarget::Repo { found, .. }) = opened else {
            panic!("the link opens no file: {opened:?}");
        };
        assert_eq!(found.from, from);
        let file = self.file();
        let drawn = file.clone();
        pump_until(&mut self.vcx, "the file is read", move |vcx| {
            vcx.read(|cx| drawn.read(cx).loaded().is_some())
        });
        self.vcx
            .read(|cx| file.read(cx).loaded().unwrap().origin.clone())
    }
}

#[test]
fn a_link_in_the_chat_opens_the_leads_own_file_and_follows_it_to_main() {
    let mut o = opened();
    let project = o.project;
    o.run
        .rt
        .block_on(o.client.request(x100_proto::PauseProject { project }))
        .unwrap();
    let path = "src/later.rs";
    let named = o.say("src/later.rs is where it goes.");
    let post = leak(format!("post-message:{named}"));
    pump_until(&mut o.vcx, "the message is drawn", |vcx| {
        bounds(vcx, post).is_some()
    });
    for _ in 0..20 {
        pump(&mut o.vcx);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(o.click_start_of(named), None, "it is nowhere yet");

    let state = o.client.project(project).unwrap();
    let lead = state.project().unwrap().lead;
    let dir = o.run.rt.block_on(code_dir(&o.client, project));
    let worktree = x100_store::Git::new(dir.clone()).worktree_path(lead);
    std::fs::create_dir_all(worktree.join("src")).unwrap();
    std::fs::write(worktree.join(path), "fn later() {}\n").unwrap();
    o.say("Is it written?");
    let origin = o.click_until_from(named, FileFrom::Worktree { agent: lead });
    assert!(origin.contains("worktree"), "{origin}");

    commit_files(&dir, &[(path, "fn later() {}\n")], "It lands");
    std::fs::remove_dir_all(&worktree).unwrap();
    o.say("Has it landed?");
    let origin = o.click_until_from(named, FileFrom::Main);
    assert!(origin.starts_with("main at "), "{origin}");
}

#[test]
fn later_pages_come_from_where_the_first_was_read_whatever_the_link_says() {
    let mut o = opened();
    let lead = o.client.project(o.project).unwrap().project().unwrap().lead;
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    let path = "docs/long.txt";
    let landed = "main's line\n".repeat(250_000);
    commit_files(&dir, &[(path, &landed)], "A long file");
    let target = FileTarget::Repo {
        project: o.project,
        found: FoundPath {
            path: path.into(),
            from: FileFrom::Worktree { agent: lead },
        },
        line: None,
    };
    let side = o.side();
    side.update(&mut o.vcx, |s, cx| s.push(Entry::File(target), cx));
    pump(&mut o.vcx);
    let file = o.file();
    let read = |vcx: &mut VisualTestContext| {
        vcx.read(|cx| {
            file.read(cx)
                .loaded()
                .map(|l| (l.data.len(), l.next.is_some()))
        })
    };
    pump_until(&mut o.vcx, "the first page is read at main", |vcx| {
        read(vcx).is_some_and(|(len, more)| len < landed.len() && more)
    });

    let worktree = x100_store::Git::new(dir).worktree_path(lead).join(path);
    std::fs::create_dir_all(worktree.parent().unwrap()).unwrap();
    std::fs::write(&worktree, "another run's\n".repeat(250_000)).unwrap();
    icon_with_tip(&mut o.vcx, "file-more", "Read the next part");
    click(&mut o.vcx, "file-more");
    pump_until(&mut o.vcx, "the last page is read", |vcx| {
        read(vcx).is_some_and(|(_, more)| !more)
    });
    let whole = o
        .vcx
        .read(|cx| file.read(cx).loaded().unwrap().data.clone());
    assert!(whole == landed.as_bytes(), "the pages are one file's");
}

#[test]
fn each_kind_of_file_gets_its_own_preview_and_a_credential_file_is_refused() {
    let mut o = opened();
    let csv = o.show("data/rows.csv");
    o.vcx.read(|cx| {
        let Some(Body::Table(table)) = csv.read(cx).body() else {
            panic!("a CSV is a table")
        };
        let t = table.read(cx).table();
        assert_eq!(t.head, ["name", "note", "count"]);
        assert_eq!(t.rows[0], ["Ada, Countess", "first line\nsecond line", "3"]);
        assert_eq!(t.rows.len(), 2);
    });
    for cell in [
        "table-head-0",
        "table-cell-0-0",
        "table-cell-0-1",
        "table-cell-1-2",
    ] {
        assert!(bounds(&mut o.vcx, cell).is_some(), "{cell} is drawn");
    }
    let head = bounds(&mut o.vcx, "table-head-1").unwrap();
    let cell = bounds(&mut o.vcx, "table-cell-0-1").unwrap();
    assert_eq!(
        head.left(),
        cell.left(),
        "a column lines up under its header"
    );

    let md = o.show("docs/guide.md");
    assert!(matches!(
        md.read_with(&o.vcx, |f, _| f
            .body()
            .map(|b| matches!(b, Body::Markdown(..)))),
        Some(true)
    ));
    assert!(bounds(&mut o.vcx, "file-markdown").is_some());
    click(&mut o.vcx, "file-source");
    assert!(md.read_with(&o.vcx, |f, _| f.showing_source()));
    assert!(bounds(&mut o.vcx, "text-view").is_some());

    let session = o.session();
    let side = o.side();
    let stack_before = o.vcx.read(|cx| side.read(cx).stack());
    o.push_file("docs/manual.pdf");
    assert_eq!(
        o.vcx.read(|cx| side.read(cx).stack()),
        stack_before,
        "a PDF opens in the fullscreen lightbox, not in the side panel"
    );
    pump_until(
        &mut o.vcx,
        "the PDF opens in the fullscreen lightbox",
        |vcx| {
            vcx.read(|cx| {
                session
                    .read(cx)
                    .lightbox()
                    .is_some_and(|lb| lb.read(cx).is_pdf())
            })
        },
    );
    let pdf_lb = o.vcx.read(|cx| session.read(cx).lightbox()).unwrap();
    assert_eq!(pdf_lb.read_with(&o.vcx, |l, _| l.count()), 2);
    assert_eq!(pdf_lb.read_with(&o.vcx, |l, _| l.showing()), 0);
    assert!(bounds(&mut o.vcx, "lightbox").is_some());
    assert!(bounds(&mut o.vcx, "lightbox-next").is_some());
    click(&mut o.vcx, "lightbox-next");
    assert_eq!(pdf_lb.read_with(&o.vcx, |l, _| l.showing()), 1);
    let fitted = pdf_lb.read_with(&o.vcx, |l, _| l.frame().unwrap());
    click(&mut o.vcx, "lightbox-zoom-in");
    let zoomed = pdf_lb.read_with(&o.vcx, |l, _| l.frame().unwrap());
    assert!(zoomed.zoom > fitted.zoom, "zoom-in button zooms the PDF");
    click(&mut o.vcx, "lightbox-close");
    assert!(o.vcx.read(|cx| session.read(cx).lightbox()).is_none());

    o.push_file("docs/demo.gif");
    pump_until(
        &mut o.vcx,
        "the GIF opens in the fullscreen lightbox",
        |vcx| {
            vcx.read(|cx| {
                session
                    .read(cx)
                    .lightbox()
                    .is_some_and(|lb| !lb.read(cx).is_loading() && lb.read(cx).count() == 1)
            })
        },
    );
    assert!(bounds(&mut o.vcx, "lightbox").is_some());
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(o.vcx.read(|cx| session.read(cx).lightbox()).is_none());

    o.push_file("docs/demo.mp4");
    pump_until(
        &mut o.vcx,
        "the video opens in the fullscreen lightbox",
        |vcx| {
            vcx.read(|cx| {
                session
                    .read(cx)
                    .lightbox()
                    .is_some_and(|lb| lb.read(cx).is_video())
            })
        },
    );
    for action in ["lightbox-open", "lightbox-reveal", "lightbox-close"] {
        assert!(bounds(&mut o.vcx, action).is_some(), "{action}");
    }
    assert!(
        bounds(&mut o.vcx, "lightbox-video-fallback").is_some(),
        "with no web view helper, the video fallback card is drawn"
    );
    click(&mut o.vcx, "lightbox-close");
    assert!(o.vcx.read(|cx| session.read(cx).lightbox()).is_none());

    o.show("web/index.html");
    for (icon, tip) in [
        ("file-source", "Show the source"),
        ("file-copy-path", "Copy the path"),
        ("file-show-folder", "Show in folder"),
        ("file-open-system", "Open with the system's app"),
    ] {
        icon_with_tip(&mut o.vcx, icon, tip);
    }
    assert!(
        bounds(&mut o.vcx, "file-html-fallback").is_some(),
        "with no web view here the source is shown"
    );
    assert!(bounds(&mut o.vcx, "file-html-open").is_some());

    let blob = o.show("blob.bin");
    assert_eq!(
        blob.read_with(&o.vcx, |f, _| f.loaded().map(|l| (l.kind, l.size))),
        Some((FileKind::Other, 6))
    );
    assert!(
        bounds(&mut o.vcx, "file-card").is_some(),
        "an unknown file gets its card"
    );

    let secret = o.show("web/.env");
    let why = secret.read_with(&o.vcx, |f, _| f.refused().map(str::to_owned));
    assert_eq!(why, Some(format!("{CREDENTIAL_REFUSAL}.")));
    assert!(bounds(&mut o.vcx, "file-refused").is_some());
}

#[test]
fn a_thumbnail_opens_the_lightbox_which_zooms_at_the_pointer_pans_moves_on_and_closes() {
    let mut o = opened();
    let session = o.session();
    let thumb = leak(format!("thumb-message:{}-0", o.message));
    click(&mut o.vcx, thumb);
    let lightbox = o
        .vcx
        .read(|cx| session.read(cx).lightbox())
        .expect("the lightbox opens");
    assert!(bounds(&mut o.vcx, "lightbox").is_some());
    assert!(bounds(&mut o.vcx, "lightbox-toolbar").is_some());
    assert!(bounds(&mut o.vcx, "lightbox-close").is_some());
    assert!(bounds(&mut o.vcx, "lightbox-next").is_some());
    assert!(bounds(&mut o.vcx, "lightbox-prev").is_some());
    let frame = |vcx: &VisualTestContext| lightbox.read_with(vcx, |l, _| l.frame().unwrap());
    let fitted = frame(&o.vcx);
    assert!(fitted.is_fitted());

    let pointer = point(px(900.), px(300.));
    let under = |f: x100_app::lightbox::Frame| {
        (
            (900. - f.viewport.width / 2. - f.offset.x) / f.zoom,
            (300. - f.viewport.height / 2. - f.offset.y) / f.zoom,
        )
    };
    let before = under(fitted);
    o.vcx.simulate_event(gpui::ScrollEvent {
        position: pointer,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(240.))),
        ..Default::default()
    });
    pump(&mut o.vcx);
    let zoomed = frame(&o.vcx);
    assert!(
        zoomed.zoom > fitted.zoom * 1.5,
        "{} then {}",
        fitted.zoom,
        zoomed.zoom
    );
    let after = under(zoomed);
    assert!(
        (before.0 - after.0).abs() < 0.5 && (before.1 - after.1).abs() < 0.5,
        "the point under the pointer stays: {before:?} {after:?}"
    );

    o.vcx
        .simulate_mouse_down(pointer, gpui::MouseButton::Left, Modifiers::none());
    o.vcx.simulate_mouse_move(
        point(px(840.), px(260.)),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    o.vcx.simulate_mouse_up(
        point(px(840.), px(260.)),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    pump(&mut o.vcx);
    let panned = frame(&o.vcx);
    assert!(
        (panned.offset.x - zoomed.offset.x + 60.).abs() < 0.5
            && (panned.offset.y - zoomed.offset.y + 40.).abs() < 0.5,
        "dragging pans: {:?} then {:?}",
        zoomed.offset,
        panned.offset
    );
    assert!(
        o.vcx.read(|cx| session.read(cx).lightbox()).is_some(),
        "a drag does not close it"
    );

    o.vcx.simulate_keystrokes("right");
    pump(&mut o.vcx);
    assert_eq!(lightbox.read_with(&o.vcx, |l, _| l.showing()), 1);
    assert!(frame(&o.vcx).is_fitted(), "the next image opens fitted");
    o.vcx.simulate_keystrokes("0");
    pump(&mut o.vcx);
    let actual = frame(&o.vcx);
    assert_eq!(actual.zoom, 1.0, "0 shows the image at 100%");
    assert!(!actual.is_fitted(), "the window is smaller than the image");
    o.vcx.simulate_keystrokes("0");
    pump(&mut o.vcx);
    assert!(frame(&o.vcx).is_fitted(), "0 again fits it");
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(o.vcx.read(|cx| session.read(cx).lightbox()).is_none());
    assert!(bounds(&mut o.vcx, "lightbox").is_none());

    click(&mut o.vcx, thumb);
    assert!(o.vcx.read(|cx| session.read(cx).lightbox()).is_some());
    o.vcx
        .simulate_click(point(px(4.), px(4.)), Modifiers::none());
    pump(&mut o.vcx);
    assert!(
        o.vcx.read(|cx| session.read(cx).lightbox()).is_none(),
        "a click on the backdrop closes it"
    );
}
