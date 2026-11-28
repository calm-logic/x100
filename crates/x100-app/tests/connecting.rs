//! A window opened on a client that may still be connecting ends up on the daemon's projects
//! whatever the order of things: when the client took its first snapshot before the window
//! subscribed, as through the WSL relay, where the opening animation outlasts the handshake; and
//! when the daemon went away during the first handshake and came back. While it waits, after a
//! few seconds, the window says which step it waits on.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use gpui::{VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_client::{Client, ClientError, Options};
use x100_core::id::ProjectId;

fn open(
    run: &mut Run,
    client: Client,
    ready: tokio::sync::oneshot::Receiver<Result<(), ClientError>>,
    failed: Rc<Cell<bool>>,
) -> (WindowHandle<Shell>, VisualTestContext) {
    let window = run
        .cx
        .update(|cx| x100_app::open_main(cx, client, ready, Arc::new(|_, _| {}), failed))
        .expect("a window");
    let vcx = VisualTestContext::from_window(window.into(), &run.cx);
    (window, vcx)
}

fn says(window: WindowHandle<Shell>, vcx: &mut VisualTestContext) -> Option<String> {
    vcx.read(|cx| window.read(cx).unwrap().says(cx))
        .map(|s| s.to_string())
}

fn selected(window: WindowHandle<Shell>, vcx: &mut VisualTestContext) -> Option<ProjectId> {
    vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected())
}

fn start(
    run: &Run,
) -> (
    Client,
    tokio::sync::oneshot::Receiver<Result<(), ClientError>>,
) {
    let mut options = Options::new(run.daemon.socket(), "x100-app");
    options.startup_timeout = WAIT;
    let _inside = run.rt.enter();
    Client::start(options)
}

#[test]
fn a_window_made_after_the_client_took_its_snapshot_opens_on_the_first_project() {
    let mut run = Run::start();
    let project = run.fernleaf_project(&run.client());

    // The client connects and takes its snapshot before any window subscribes to it: its
    // `Reset` and `Connection` have both gone by, and `ready` has said `Ok`.
    let (client, ready) = start(&run);
    run.rt
        .block_on(client.wait_for(WAIT, |s| s.daemon.project(project).map(|_| ())))
        .expect("the client holds the project");
    std::thread::sleep(Duration::from_millis(200));

    let failed = Rc::new(Cell::new(false));
    let (window, mut vcx) = open(&mut run, client, ready, failed.clone());
    pump_until(&mut vcx, "the window takes the client's state", |vcx| {
        says(window, vcx).is_none()
    });
    assert_eq!(
        selected(window, &mut vcx),
        Some(project),
        "it opens on the first project, not on a new one"
    );
    assert!(bounds(&mut vcx, "instead-of-projects").is_none());
    assert!(!failed.get());
}

#[test]
fn a_first_connection_cut_off_before_its_snapshot_is_tried_again() {
    let mut run = Run::start();
    let project = run.fernleaf_project(&run.client());
    run.daemon.stop();

    // Something answers on the daemon's socket and hangs up before saying welcome, as a relay
    // does when it is restarted during the first handshake.
    let socket = run.daemon.socket();
    let _ = std::fs::remove_file(&socket);
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("the socket");
    let (cut, was_cut) = std::sync::mpsc::channel();
    let hang_up = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("the client connects");
        drop(stream);
        drop(listener);
        let _ = cut.send(());
    });

    let (client, ready) = start(&run);
    let failed = Rc::new(Cell::new(false));
    let (window, mut vcx) = open(&mut run, client, ready, failed.clone());
    was_cut
        .recv_timeout(WAIT)
        .expect("the first connection was cut off");
    hang_up.join().unwrap();
    let _ = std::fs::remove_file(&socket);
    // The cut reaches the window before the daemon is back.
    pump(&mut vcx);
    assert!(
        says(window, &mut vcx).is_some_and(|s| s.starts_with("Connecting to the daemon…")),
        "{:?}",
        says(window, &mut vcx)
    );

    run.daemon.restart(START);
    pump_until(&mut vcx, "the window takes the daemon's state", |vcx| {
        says(window, vcx).is_none()
    });
    assert_eq!(selected(window, &mut vcx), Some(project));
    assert!(!failed.get(), "the client did not give up");
}

#[test]
fn a_window_connecting_for_a_while_says_which_step_it_waits_on() {
    let mut run = Run::start();
    let project = run.fernleaf_project(&run.client());
    run.daemon.stop();

    let (client, ready) = start(&run);
    let failed = Rc::new(Cell::new(false));
    let (window, mut vcx) = open(&mut run, client, ready, failed.clone());
    pump(&mut vcx);
    assert_eq!(
        says(window, &mut vcx).as_deref(),
        Some("Connecting to the daemon…"),
        "at first it only says it is connecting"
    );

    let until = Instant::now() + WAIT;
    let said = loop {
        pump(&mut vcx);
        let said = says(window, &mut vcx).unwrap_or_default();
        if said != "Connecting to the daemon…" {
            break said;
        }
        assert!(Instant::now() < until, "it never said what it waits on");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        said.starts_with(
            "Connecting to the daemon… Nothing has answered yet, and x100 keeps trying. The last \
             try: "
        ),
        "{said}"
    );

    run.daemon.restart(START);
    pump_until(&mut vcx, "the window takes the daemon's state", |vcx| {
        says(window, vcx).is_none()
    });
    assert_eq!(selected(window, &mut vcx), Some(project));
    assert!(!failed.get());
}
