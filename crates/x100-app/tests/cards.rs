mod common;

use std::sync::{Arc, Mutex};

use common::*;
use gpui::{VisualTestContext, WindowHandle};
use x100_app::agents::CardShown;
use x100_app::shell::Shell;
use x100_client::Client;
use x100_core::control::StopTarget;
use x100_core::fold::{Act, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::settings::DaemonSetting;
use x100_proto::{CreateProject, PauseProject, ResumeProject, SetDaemonSetting};

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "\nKEYS" }
steps = [
  { call = { task = { raise = { title = "KEYS", ask = "KEYS.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { ask = { text = "Which one?", header = "Choice", options = [{ label = "First", description = "Go with first." }, { label = "Second", description = "Go with second." }] } } },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Asked.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "\nCARRY ON" }
steps = [
  { text = "Carrying on." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Started.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "\nASK" }
steps = [
  { call = { ask = { text = "Forest greens or ocean blues?", header = "Palette", options = [ { label = "Forest", description = "Greens", recommended = true }, { label = "Ocean", description = "Blues" } ] } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

fn project(run: &Run, client: &Client, name: &str) -> ProjectId {
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New { name: name.into() },
            settings: None,
        }))
        .expect("a project")
        .project;
    run.rt
        .block_on(client.send_chat(project, "Hello.", vec![], None))
        .expect("the first message is sent");
    run.settle(client, project);
    project
}

fn new_project(run: &Run, client: &Client, name: &str) -> ProjectId {
    run.rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New { name: name.into() },
            settings: None,
        }))
        .expect("a project")
        .project
}

fn pause(run: &Run, client: &Client, project: ProjectId) {
    run.rt
        .block_on(client.request(PauseProject { project }))
        .expect("paused");
}

fn resume(run: &Run, client: &Client, project: ProjectId) {
    run.rt
        .block_on(client.request(ResumeProject { project }))
        .expect("resumed");
}

fn open(card: &CardShown, label: &str) -> bool {
    card.label == label && card.settled.is_none()
}

fn count(window: WindowHandle<Shell>, vcx: &mut VisualTestContext, name: &str) -> usize {
    vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        shell
            .sidebar()
            .read(cx)
            .lines(cx)
            .into_iter()
            .find(|l| l.name == name)
            .unwrap_or_else(|| panic!("no row for {name}"))
            .open
    })
}

fn pending_orb(name: &str) -> &'static str {
    leak(format!("project-status-Stuck-{name}"))
}

fn no_needs_you(vcx: &mut VisualTestContext) {
    assert!(bounds(vcx, "needs-you").is_none(), "no Needs you row");
    assert!(bounds(vcx, "needs").is_none(), "no Needs you list");
}

#[test]
fn a_pause_is_a_card_whose_resume_settles_it_and_its_row_counts_it_and_notifies_once() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let orchard = project(&run, &client, "Orchard");
    let meadow = project(&run, &client, "Meadow");

    let sent: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let noted = Arc::clone(&sent);
    let (window, mut vcx) = run.open_noting(
        client.clone(),
        Arc::new(move |t, b| noted.lock().unwrap().push((t, b))),
    );
    pump_until(&mut vcx, "both projects are listed", |vcx| {
        bounds(vcx, "project-Orchard").is_some() && bounds(vcx, "project-Meadow").is_some()
    });
    no_needs_you(&mut vcx);
    for name in ["Orchard", "Meadow"] {
        assert_eq!(count(window, &mut vcx, name), 0, "nothing is open");
        assert!(
            bounds(&mut vcx, pending_orb(name)).is_none(),
            "no yellow orb shows"
        );
    }
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(orchard, cx));
    vcx.update(|window, _| window.activate_window());
    pump(&mut vcx);

    pause(&run, &client, meadow);
    pump_until(&mut vcx, "Meadow's row counts its pause", |vcx| {
        count(window, vcx, "Meadow") == 1 && bounds(vcx, pending_orb("Meadow")).is_some()
    });
    assert!(bounds(&mut vcx, pending_orb("Orchard")).is_none());
    {
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0].0, "Meadow · Paused", "{sent:?}");
        assert_eq!(sent[0].1, "You paused this project", "{sent:?}");
    }

    pause(&run, &client, orchard);
    pump_until(&mut vcx, "Orchard's row counts its pause", |vcx| {
        count(window, vcx, "Orchard") == 1
    });
    assert_eq!(
        sent.lock().unwrap().len(),
        1,
        "the project in front is not notified"
    );
    vcx.deactivate_window();
    pump(&mut vcx);
    resume(&run, &client, orchard);
    pump_until(&mut vcx, "Orchard's pause is settled", |vcx| {
        count(window, vcx, "Orchard") == 0
    });
    pause(&run, &client, orchard);
    pump_until(&mut vcx, "Orchard is paused again", |vcx| {
        count(window, vcx, "Orchard") == 1
    });
    assert_eq!(
        sent.lock().unwrap().len(),
        2,
        "out of focus, it is notified"
    );
    vcx.update(|window, _| window.activate_window());

    run.rt
        .block_on(client.request(SetDaemonSetting {
            setting: DaemonSetting::DesktopNotifications(false),
        }))
        .unwrap();
    resume(&run, &client, meadow);
    pump_until(&mut vcx, "Meadow's pause is settled", |vcx| {
        count(window, vcx, "Meadow") == 0 && bounds(vcx, pending_orb("Meadow")).is_none()
    });
    pause(&run, &client, meadow);
    pump_until(&mut vcx, "Meadow is paused again", |vcx| {
        count(window, vcx, "Meadow") == 1
    });
    assert_eq!(sent.lock().unwrap().len(), 2, "notifications are off");

    click(&mut vcx, "project-orb-Meadow");
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected()),
        Some(meadow),
        "the orb opens its project"
    );
    let card = drawn_card(window, &mut vcx, meadow, "Meadow's open pause card", |c| {
        open(c, "Paused")
    });
    no_needs_you(&mut vcx);
    assert_eq!(card.title, "You paused this project");
    assert_eq!(card.acts, vec![Act::Resume]);
    let earlier = cards(window, &mut vcx, meadow);
    assert_eq!(
        earlier.iter().filter(|c| c.label == "Paused").count(),
        2,
        "the first pause stays as a settled card: {earlier:?}"
    );
    let resume_button = leak(card.button(Act::Resume));
    assert!(bounds(&mut vcx, resume_button).is_some(), "Resume is drawn");

    click(&mut vcx, resume_button);
    pump_for(&mut vcx, &client, ("Resume resumes Meadow", WAIT), |s| {
        (!s.projects.get(&meadow)?.is_paused()).then_some(())
    });
    let settled = drawn_card(
        window,
        &mut vcx,
        meadow,
        "the card is settled in place",
        |c| c.key == card.key && c.settled.is_some(),
    );
    let words = settled.settled.clone().unwrap();
    assert!(words.starts_with("Resumed by you · "), "{words}");
    assert!(settled.acts.is_empty(), "{settled:?}");
    assert!(
        bounds(&mut vcx, resume_button).is_none(),
        "a settled card has no buttons"
    );
    assert!(bounds(&mut vcx, leak(format!("{}-settled", card.selector()))).is_some());
    pump_until(&mut vcx, "Meadow's alert clears", |vcx| {
        count(window, vcx, "Meadow") == 0 && bounds(vcx, pending_orb("Meadow")).is_none()
    });
    assert_eq!(count(window, &mut vcx, "Orchard"), 1);
}

#[test]
fn a_stopped_task_and_a_pause_are_open_cards_beside_a_settled_one_and_start_again_settles_its_card()
{
    use x100_core::task::TaskState;

    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let id = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt.block_on(seed_request(&client, id));
    run.rt
        .block_on(client.send_chat(id, "KEYS", vec![], None))
        .unwrap();
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            let t = p.tasks().find(|t| t.task.title == "KEYS")?;
            let lead = p.project()?.lead;
            let held = matches!(&t.state, TaskState::Pending(a) if a.assignee == lead);
            (held && !p.agent(lead)?.waits.is_empty()).then_some(())
        }))
        .expect("the raised task is Pending with the project lead until its next turn");
    run.rt
        .block_on(client.send_chat(id, "CARRY ON", vec![], None))
        .unwrap();
    let task = run
        .rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            let t = p.tasks().find(|t| t.task.title == "KEYS")?;
            let waits = p.agent(p.project()?.lead)?.waits.len();
            (matches!(t.state, TaskState::InProgress(_)) && waits > 0).then_some(t.task.id)
        }))
        .expect("the project lead waits on its task");
    pause(&run, &client, id);
    resume(&run, &client, id);
    run.rt
        .block_on(client.request(x100_proto::StopWork {
            project: id,
            target: StopTarget::Task(task),
        }))
        .expect("the task stops");
    pause(&run, &client, id);

    let (window, mut vcx) = run.open(client.clone());
    vcx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(1100.)));
    let stopped = drawn_card(window, &mut vcx, id, "the stopped task's card", |c| {
        open(c, "Stopped")
    });
    let paused = drawn_card(window, &mut vcx, id, "the open pause card", |c| {
        open(c, "Paused")
    });
    let earlier = drawn_card(window, &mut vcx, id, "the settled pause card", |c| {
        c.label == "Paused" && c.settled.is_some()
    });
    no_needs_you(&mut vcx);
    assert_eq!(
        stopped.waiting.kind,
        WaitingKind::Stopped {
            target: StopTarget::Task(task)
        }
    );
    assert!(stopped.title.starts_with("You stopped "), "{stopped:?}");
    assert_eq!(stopped.acts, vec![Act::StartAgain]);
    assert_eq!(paused.acts, vec![Act::Resume]);
    assert!(
        earlier
            .settled
            .as_deref()
            .is_some_and(|s| s.starts_with("Resumed by you · ")),
        "{earlier:?}"
    );
    let order: Vec<String> = cards(window, &mut vcx, id)
        .into_iter()
        .map(|c| c.key)
        .collect();
    let at = |key: &str| order.iter().position(|k| k == key).unwrap();
    assert!(
        at(&earlier.key) < at(&stopped.key) && at(&stopped.key) < at(&paused.key),
        "cards keep the thread's time order: {order:?}"
    );
    assert!(bounds(&mut vcx, leak(paused.button(Act::Resume))).is_some());
    assert!(
        bounds(&mut vcx, leak(earlier.button(Act::Resume))).is_none(),
        "the settled pause offers no Resume"
    );
    assert!(bounds(&mut vcx, leak(format!("{}-settled", earlier.selector()))).is_some());
    let waiting = client.with_state(|s| x100_client::waiting::open(&s.projects[&id], &s.daemon));
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).open_count(id)),
        3,
        "the question in the dock, the stopped task and the pause: {waiting:?}"
    );

    click(&mut vcx, leak(stopped.button(Act::StartAgain)));
    pump_for(
        &mut vcx,
        &client,
        ("Start again starts the task", WAIT),
        |s| {
            let p = s.projects.get(&id)?;
            (!p.stops().contains_key(&StopTarget::Task(task))).then_some(())
        },
    );
    let settled = drawn_card(window, &mut vcx, id, "the stopped card is settled", |c| {
        c.key == stopped.key && c.settled.is_some()
    });
    assert!(
        settled
            .settled
            .as_deref()
            .is_some_and(|s| s.starts_with("Started again by you · ")),
        "{settled:?}"
    );
    assert!(bounds(&mut vcx, leak(stopped.button(Act::StartAgain))).is_none());
    assert!(
        client.project(id).unwrap().is_paused(),
        "Start again on the task leaves the pause alone"
    );
    assert!(
        bounds(&mut vcx, leak(paused.button(Act::Resume))).is_some(),
        "the pause card is still open"
    );
}

const SPEND: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [
  { usage = { input = 10, output = 5, cost_micros = 2000000 } },
  { text = "Spent." },
]
"#;

#[test]
fn the_usage_limit_card_allows_as_much_again_in_one_press() {
    use x100_core::money::Money;
    use x100_core::project::SettingChange;

    let mut run = Run::scripted(SPEND);
    let client = run.client();
    let id = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt
        .block_on(client.request(x100_proto::ChangeProjectSetting {
            project: id,
            change: SettingChange::Budget(Money::from_dollars(1)),
        }))
        .unwrap();
    run.rt
        .block_on(client.send_chat(id, "Spend it.", vec![], None))
        .unwrap();
    let (window, mut vcx) = run.open(client.clone());
    let card = drawn_card(window, &mut vcx, id, "the budget card", |c| {
        open(c, "Usage limit reached")
    });
    assert_eq!(card.acts, vec![Act::RaiseBudget]);
    assert!(
        card.button(Act::RaiseBudget)
            .ends_with("-allow-as-much-again")
    );
    assert!(!card.title.contains('$'));
    click(&mut vcx, leak(card.button(Act::RaiseBudget)));
    let settled = drawn_card(window, &mut vcx, id, "the budget card is settled", |c| {
        c.key == card.key && c.settled.is_some()
    });
    assert!(
        settled
            .settled
            .as_deref()
            .is_some_and(|s| s.starts_with("Usage limit raised by you · ")),
        "{settled:?}"
    );
    let budget = client
        .project(id)
        .unwrap()
        .project()
        .unwrap()
        .settings
        .budget;
    assert_eq!(
        budget,
        Money::from_dollars(3),
        "what was used and the limit again"
    );
    assert!(bounds(&mut vcx, leak(card.button(Act::RaiseBudget))).is_none());
}

fn long_notes(run: &Run, client: &Client, project: ProjectId) {
    let lines = (1..=12)
        .map(|n| format!("Line {n} of a long message."))
        .collect::<Vec<_>>()
        .join("\n");
    for n in 1..=8 {
        run.rt
            .block_on(client.send_chat(project, &format!("Note {n}.\n{lines}"), vec![], None))
            .unwrap();
    }
}

fn last_note_drawn(
    window: WindowHandle<Shell>,
    vcx: &mut VisualTestContext,
    project: ProjectId,
) -> bool {
    let notes = vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        let pane = shell.project(project)?.chat.read(cx).thread()?;
        Some(pane.read(cx).items_shown(cx))
    });
    notes.is_some_and(|items| items.iter().any(|i| i.text.starts_with("Note 8.")))
}

#[test]
fn a_yellow_orb_scrolls_the_lead_chat_to_the_oldest_open_card_or_shows_the_dock() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let orchard = project(&run, &client, "Orchard");
    pause(&run, &client, orchard);
    resume(&run, &client, orchard);
    pause(&run, &client, orchard);
    long_notes(&run, &client, orchard);
    let meadow = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Meadow".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt
        .block_on(client.send_chat(meadow, "ASK", vec![], None))
        .unwrap();
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&meadow)?;
            let open = x100_client::waiting::open(p, &s.daemon);
            let question = open
                .iter()
                .any(|w| matches!(w.kind, WaitingKind::Question { .. }));
            (question && open.iter().all(|w| !x100_core::need::is_card(&w.kind))).then_some(())
        }))
        .expect("Meadow's project lead asks a question, which waits in the dock");

    let (window, mut vcx) = run.open(client.clone());
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(orchard, cx));
    pump_until(&mut vcx, "the last note is drawn", |vcx| {
        last_note_drawn(window, vcx, orchard)
            && cards(window, vcx, orchard).len() == 2
            && count(window, vcx, "Orchard") == 1
    });
    let oldest_open = cards(window, &mut vcx, orchard)
        .into_iter()
        .find(|c| open(c, "Paused"))
        .expect("the open pause card");
    let selector = leak(oldest_open.selector());
    assert!(
        bounds(&mut vcx, selector).is_none(),
        "the chat follows its newest notes, so the card is out of sight"
    );

    session.update(&mut vcx, |s, cx| s.select(meadow, cx));
    pump_until(&mut vcx, "Meadow's row counts its question", |vcx| {
        bounds(vcx, pending_orb("Orchard")).is_some() && count(window, vcx, "Meadow") >= 1
    });
    click(&mut vcx, "project-orb-Orchard");
    pump_until(&mut vcx, "the card is in sight in the lead chat", |vcx| {
        let chat = bounds(vcx, "chat-thread");
        bounds(vcx, selector).is_some_and(|b| chat.is_some_and(|c| c.contains(&b.origin)))
    });
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected()),
        Some(orchard)
    );
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).revealing()),
        None,
        "the scroll happens once"
    );

    click(&mut vcx, "project-orb-Meadow");
    pump_until(
        &mut vcx,
        "Meadow's chat shows its question in the dock",
        |vcx| bounds(vcx, "dock-kind-question").is_some(),
    );
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected()),
        Some(meadow)
    );
    assert!(
        cards(window, &mut vcx, meadow).is_empty(),
        "no card in Meadow"
    );
}

fn earlier_lead_run(lead: x100_core::id::AgentId) -> x100_core::thread::NewThreadItem {
    use x100_core::thread::{ItemBody, NewThreadItem, ThreadKey};
    let key = ThreadKey::run(lead, x100_core::id::RunId::from_u128(0xea41));
    let lease = x100_core::run::Lease {
        run: key.run,
        generation: 1,
    };
    NewThreadItem::for_run(
        &key,
        lease,
        key.run,
        "earlier-1",
        START + std::time::Duration::from_secs(30),
        ItemBody::Text {
            text: "An earlier run of the project lead.".into(),
        },
    )
}

fn lead_runs(
    window: WindowHandle<Shell>,
    vcx: &mut VisualTestContext,
    project: ProjectId,
) -> usize {
    vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        shell
            .project(project)
            .and_then(|v| v.chat.read(cx).thread())
            .map_or(0, |pane| pane.read(cx).run_keys(cx).len())
    })
}

#[test]
fn an_open_card_older_than_every_row_the_lead_chat_read_stays_and_the_orb_reveals_it() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let orchard = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Orchard".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt
        .block_on(client.wait_for(WAIT, |s| s.projects.get(&orchard)?.project().map(|_| ())))
        .unwrap();
    run.rt
        .block_on(card_kinds::failing_after_merge(&client, orchard));
    let since = run
        .rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&orchard)?;
            x100_client::waiting::open(p, &s.daemon)
                .into_iter()
                .find(|w| matches!(w.kind, WaitingKind::AfterMerge { .. }))
                .map(|w| w.since)
        }))
        .expect("the after-merge command failed and waits for the builder");
    let later = START + std::time::Duration::from_secs(60);
    run.at(&client, later);
    long_notes(&run, &client, orchard);
    run.settle(&client, orchard);
    let meadow = project(&run, &client, "Meadow");
    let lead = client.project(orchard).unwrap().project().unwrap().lead;

    let (window, mut vcx) = run.open(client.clone());
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(orchard, cx));
    let is_card = |c: &CardShown| open(c, "After-merge command");
    pump_until(&mut vcx, "the lead chat follows its last note", |vcx| {
        last_note_drawn(window, vcx, orchard) && cards(window, vcx, orchard).iter().any(is_card)
    });
    let card = cards(window, &mut vcx, orchard)
        .into_iter()
        .find(is_card)
        .unwrap();
    assert_eq!(card.waiting.since, since);
    let selector = leak(card.selector());
    assert!(
        bounds(&mut vcx, selector).is_none(),
        "the card is above the notes, out of sight"
    );

    run.seed_thread(orchard, later, vec![earlier_lead_run(lead)]);
    run.rt
        .block_on(client.wait_for(WAIT, |s| s.projects.get(&orchard).map(|_| ())))
        .unwrap();
    let mut sent = false;
    pump_until(&mut vcx, "the daemon takes a message again", |_| {
        sent = sent
            || run
                .rt
                .block_on(client.send_chat(orchard, "One more note.", vec![], None))
                .is_ok();
        sent
    });
    pump_until(&mut vcx, "the lead chat lists the earlier run", |vcx| {
        lead_runs(window, vcx, orchard) == 2
    });
    let listed = run
        .rt
        .block_on(client.request(x100_proto::ListThreads {
            project: orchard,
            agent: Some(lead),
            task: None,
        }))
        .unwrap()
        .threads;
    assert!(
        listed
            .iter()
            .all(|t| t.key.is_child() || t.started.is_some_and(|at| at > since)),
        "the card is older than every run of the project lead: {listed:?}"
    );
    pump_until(&mut vcx, "the chat draws the new note", |vcx| {
        vcx.read(|cx| {
            let shell = window.read(cx).unwrap();
            let Some(pane) = shell
                .project(orchard)
                .and_then(|v| v.chat.read(cx).thread())
            else {
                return false;
            };
            pane.read(cx)
                .items_shown(cx)
                .iter()
                .any(|i| i.text == "One more note.")
        })
    });
    assert!(
        cards(window, &mut vcx, orchard).iter().any(is_card),
        "the open card stays in the chat though the earlier run is not read"
    );
    assert!(bounds(&mut vcx, selector).is_none(), "still out of sight");

    session.update(&mut vcx, |s, cx| s.select(meadow, cx));
    pump_until(&mut vcx, "Orchard's row counts its card", |vcx| {
        count(window, vcx, "Orchard") == 1 && bounds(vcx, pending_orb("Orchard")).is_some()
    });
    click(&mut vcx, "project-orb-Orchard");
    pump_until(&mut vcx, "the card is in sight in the lead chat", |vcx| {
        let chat = bounds(vcx, "chat-thread");
        bounds(vcx, selector).is_some_and(|b| chat.is_some_and(|c| c.contains(&b.origin)))
    });
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected()),
        Some(orchard)
    );
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).revealing()),
        None,
        "the orb found its card"
    );
}

fn text_width(vcx: &mut VisualTestContext, text: &str) -> gpui::Pixels {
    vcx.update(|window, _| {
        let run = gpui::TextRun {
            len: text.len(),
            font: gpui::font(x100_app::theme::FONT),
            color: gpui::Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .layout_line(
                text,
                x100_app::zoom::px(x100_app::theme::TEXT),
                &[run],
                None,
            )
            .width
    })
}

#[test]
fn the_project_needing_attention_has_one_marker_and_an_idle_project_has_none() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let orchard = project(&run, &client, "Orchard");
    let meadow = project(&run, &client, "Meadow");
    pause(&run, &client, orchard);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "Orchard's row counts its pause", |vcx| {
        count(window, vcx, "Orchard") == 1
            && bounds(vcx, pending_orb("Orchard")).is_some()
            && bounds(vcx, "project-Meadow").is_some()
    });
    let pad = x100_app::zoom::px(8.5);
    for name in ["Orchard", "Meadow"] {
        let shown = bounds(&mut vcx, leak(format!("project-name-{name}"))).unwrap();
        let needed = text_width(&mut vcx, name);
        assert!(
            shown.size.width >= needed,
            "{name} is cut: {shown:?} holds less than {needed:?}"
        );
    }

    for (name, state) in [("Orchard", "Stuck"), ("Meadow", "Inactive")] {
        let row = bounds(&mut vcx, leak(format!("project-{name}"))).unwrap();
        let label = bounds(&mut vcx, leak(format!("project-name-{name}"))).unwrap();
        if state == "Inactive" {
            assert!(bounds(&mut vcx, "project-orb-Meadow").is_none());
            for label in ["Working", "Stuck", "Inactive"] {
                assert!(bounds(&mut vcx, leak(format!("project-status-{label}-Meadow"))).is_none());
            }
            assert!(row.right() - label.right() <= pad);
            continue;
        }
        let orb = bounds(&mut vcx, leak(format!("project-orb-{name}"))).unwrap();
        let dot = bounds(&mut vcx, leak(format!("project-status-{state}-{name}"))).unwrap();
        assert!(label.right() <= orb.left());
        assert!(row.right() - orb.right() <= pad);
        assert!(orb.size.width >= gpui::px(24.) && orb.size.height >= gpui::px(24.));
        assert!((dot.size.width - x100_app::zoom::px(7.)).abs() <= gpui::px(0.5));
        for other in ["Working", "Inactive", "Stuck"]
            .into_iter()
            .filter(|s| *s != state)
        {
            assert!(bounds(&mut vcx, leak(format!("project-status-{other}-{name}"))).is_none());
        }
    }
    let heading = bounds(&mut vcx, "projects-heading").unwrap();
    let add = bounds(&mut vcx, "new-project").unwrap();
    assert!(heading.contains(&add.center()));
    icon_with_tip(&mut vcx, "new-project", "New project");

    click(&mut vcx, "project-Meadow");
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    assert_eq!(vcx.read(|cx| session.read(cx).selected()), Some(meadow));
    assert_eq!(vcx.read(|cx| session.read(cx).revealing()), None);
}

const REFUSED: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [{ fail = "key_refused" }]
"#;

#[test]
fn a_refused_key_that_lasts_is_a_passive_card_and_is_notified_once() {
    let mut run = Run::scripted(REFUSED);
    let client = run.client();
    let id = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    let sent: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let noted = Arc::clone(&sent);
    let (window, mut vcx) = run.open_noting(
        client.clone(),
        Arc::new(move |t, b| noted.lock().unwrap().push((t, b))),
    );
    vcx.deactivate_window();
    pump(&mut vcx);
    run.rt
        .block_on(client.send_chat(id, "Hello.", vec![], None))
        .unwrap();
    let since = run
        .rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            let since = s.daemon.blocked().next()?.1.since;
            (p.leases().any(|l| !l.state.is_live()) && p.live_leases().next().is_none())
                .then_some(since)
        }))
        .expect("the harness is blocked and the refused connection has ended");
    pump(&mut vcx);
    assert!(
        cards(window, &mut vcx, id).is_empty(),
        "not while the daemon tries it"
    );
    assert!(sent.lock().unwrap().is_empty());

    run.rt
        .block_on(client.request(x100_proto::SetClock {
            at: since + x100_core::harness::KEY_REFUSED_LIMIT,
        }))
        .unwrap();
    let card = drawn_card(window, &mut vcx, id, "the harness card", |c| {
        open(c, "Harness")
    });
    assert!(card.title.contains("still refuses its key"), "{card:?}");
    assert!(card.acts.is_empty(), "no daemon action: {card:?}");
    assert!(bounds(&mut vcx, leak(format!("{}-acknowledge", card.selector()))).is_some());
    {
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(sent[0].1.contains("still refuses its key"), "{sent:?}");
    }
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).open_count(id)),
        1
    );
}

#[test]
fn acknowledging_payment_leaves_the_card_and_other_needs_and_remembers_only_that_occurrence() {
    use x100_core::harness::Blocked;
    use x100_core::project::SettingChange;
    use x100_proto::ChangeProjectSetting;

    let refused = REFUSED.replace("key_refused", "payment_refused");
    let fallback = SCRIPT
        .replace("fake-anthropic", "fake-openai")
        .replace("fake-small", "fake-fallback")
        .replace("input = 1.0, output = 5.0", "input = 2.0, output = 8.0")
        .replace(
            "\n]\n\n[[turn]]\nrepeat = true",
            r#"
  { call = { ask = { text = "Which font?", header = "Font", options = [ { label = "Serif", description = "With serifs" }, { label = "Sans", description = "Without serifs" } ] } } },
]

[[turn]]
repeat = true"#,
        );
    let mut run = Run::scripted_many(&[("cheap.toml", &refused), ("fallback.toml", &fallback)]);
    let client = run.client();
    let ezsign = project(&run, &client, "ezsign");
    let meadow = project(&run, &client, "Meadow");
    let config = tempfile::tempdir().unwrap();
    run.cx
        .update(|cx| x100_app::acknowledgement::remember(cx, config.path().into()));
    let (window, mut vcx) = run.open(client.clone());

    pump_until(
        &mut vcx,
        "the shared payment problem lights both rows",
        |vcx| {
            ["ezsign", "Meadow"]
                .into_iter()
                .all(|name| bounds(vcx, pending_orb(name)).is_some())
        },
    );
    click(&mut vcx, "project-orb-ezsign");
    let alert = drawn_card(
        window,
        &mut vcx,
        ezsign,
        "payment refusal is in view",
        |c| open(c, "Harness"),
    );
    let WaitingKind::Harness {
        harness,
        why: Blocked::PaymentRefused,
        ..
    } = alert.waiting.kind
    else {
        panic!("{alert:?}");
    };
    assert!(alert.title.contains("was refused for payment"), "{alert:?}");
    assert!(alert.title.contains("tries it again every 1h"), "{alert:?}");
    assert!(bounds(&mut vcx, "lead-status-Stuck").is_some());
    assert!(bounds(&mut vcx, "thread-model").is_none());
    assert!(bounds(&mut vcx, "thread-status").is_none());
    let acknowledge = leak(format!("{}-acknowledge", alert.selector()));
    icon_with_tip(&mut vcx, acknowledge, "Acknowledge alert");
    let markers_dir = config.path().join(ezsign.to_string());
    std::fs::File::create(&markers_dir).unwrap();
    click(&mut vcx, acknowledge);
    pump_until(
        &mut vcx,
        "a write error leaves the card actionable",
        |vcx| {
            bounds(vcx, leak(format!("{}-error", alert.selector()))).is_some()
                && bounds(vcx, acknowledge).is_some()
                && count(window, vcx, "ezsign") == 1
        },
    );
    std::fs::remove_file(&markers_dir).unwrap();
    click(&mut vcx, acknowledge);
    pump_until(&mut vcx, "the desktop marks the payment card seen", |vcx| {
        bounds(vcx, "project-ezsign").is_some()
            && bounds(vcx, "project-orb-ezsign").is_none()
            && bounds(vcx, "lead-orb").is_some()
            && bounds(vcx, "lead-status-Working").is_none()
            && bounds(vcx, "lead-status-Stuck").is_none()
            && bounds(vcx, "lead-status-Inactive").is_none()
            && bounds(vcx, acknowledge).is_none()
    });
    let seen = drawn_card(
        window,
        &mut vcx,
        ezsign,
        "the open card stays in chat",
        |c| c.key == alert.key && c.acknowledged,
    );
    assert_eq!(seen.title, alert.title);
    assert!(seen.settled.is_none());
    assert!(bounds(&mut vcx, pending_orb("Meadow")).is_some());
    let stored = run
        .rt
        .block_on(client.request(x100_proto::OpenNeeds { project: ezsign }))
        .unwrap();
    assert!(stored.needs.iter().any(|row| row.item_id == alert.key));
    assert!(client.with_state(|s| {
        s.daemon
            .blocked()
            .any(|(id, b)| id == harness && b.why == Blocked::PaymentRefused)
    }));
    let markers: Vec<_> = std::fs::read_dir(markers_dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .collect();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].metadata().unwrap().len(), 0);

    vcx.update(|window, _| window.remove_window());
    drop(vcx);
    run.cx = gpui::TestAppContext::single();
    run.cx.update(|cx| {
        x100_app::init(cx);
        x100_app::acknowledgement::remember(cx, config.path().into());
    });
    let (window, mut vcx) = run.open(client.clone());
    pump_until(
        &mut vcx,
        "the new desktop session reloads the acknowledgement",
        |vcx| {
            bounds(vcx, "project-ezsign").is_some()
                && bounds(vcx, "project-orb-ezsign").is_none()
                && bounds(vcx, pending_orb("Meadow")).is_some()
        },
    );
    click(&mut vcx, "project-ezsign");
    drawn_card(
        window,
        &mut vcx,
        ezsign,
        "the card is still acknowledged",
        |c| c.key == alert.key && c.acknowledged && c.settled.is_none(),
    );
    assert!(bounds(&mut vcx, acknowledge).is_none());

    run.at(&client, START + std::time::Duration::from_secs(5));
    long_notes(&run, &client, ezsign);
    run.settle(&client, ezsign);
    run.rt
        .block_on(client.send_chat(ezsign, "ASK", vec![], None))
        .unwrap();
    pump_for(
        &mut vcx,
        &client,
        ("the fallback asks two questions", WAIT),
        |s| (s.projects.get(&ezsign)?.open_questions().count() == 2).then_some(()),
    );
    pause(&run, &client, ezsign);
    pump_until(
        &mut vcx,
        "the pause and questions light the same orb",
        |vcx| count(window, vcx, "ezsign") == 3 && bounds(vcx, pending_orb("ezsign")).is_some(),
    );
    click(&mut vcx, "project-orb-ezsign");
    let paused = drawn_card(
        window,
        &mut vcx,
        ezsign,
        "the orb jumps to the pause",
        |c| open(c, "Paused"),
    );
    assert!(bounds(&mut vcx, leak(alert.selector())).is_none());
    assert!(bounds(&mut vcx, leak(format!("{}-acknowledge", paused.selector()))).is_none());
    click(&mut vcx, leak(paused.button(Act::Resume)));
    pump_until(&mut vcx, "only the questions need attention", |vcx| {
        count(window, vcx, "ezsign") == 2
    });
    click(&mut vcx, "project-orb-ezsign");
    pump_until(
        &mut vcx,
        "the orb reaches the dock past the acknowledged card",
        |vcx| bounds(vcx, "dock-kind-question").is_some(),
    );
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).revealing()),
        None
    );

    let allow = |allowed| {
        run.rt
            .block_on(client.request(ChangeProjectSetting {
                project: ezsign,
                change: SettingChange::Allow { harness, allowed },
            }))
            .unwrap();
    };
    allow(false);
    pump_until(
        &mut vcx,
        "the old card settles when the project drops that harness",
        |vcx| {
            cards(window, vcx, ezsign)
                .iter()
                .any(|c| c.key == alert.key && c.settled.is_some())
        },
    );
    allow(true);
    pump_until(
        &mut vcx,
        "the same block returns to chat acknowledged",
        |vcx| {
            count(window, vcx, "ezsign") == 2
                && cards(window, vcx, ezsign)
                    .iter()
                    .any(|c| open(c, "Harness") && c.key != alert.key && c.acknowledged)
        },
    );
    assert_eq!(count(window, &mut vcx, "Meadow"), 1);
    assert!(client.project(meadow).is_some());
}

fn acknowledge_alert(vcx: &mut VisualTestContext, alert: &CardShown) -> &'static str {
    let button = leak(format!("{}-acknowledge", alert.selector()));
    click(vcx, button);
    button
}

#[test]
fn an_offline_reason_round_trip_renews_the_alert_and_reconnect_clears_open_cards() {
    use x100_core::event::{DaemonEvent, ProjectEvent};
    use x100_core::harness::Blocked;
    use x100_core::party::Actor;

    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let id = project(&run, &client, "Orchard");
    let other = project(&run, &client, "Meadow");
    let harness = client.with_state(|s| s.daemon.harnesses().next().unwrap().id);
    let at = START + std::time::Duration::from_secs(5);
    let payment = DaemonEvent::HarnessBlocked {
        harness,
        why: Blocked::PaymentRefused,
    };
    let login = DaemonEvent::HarnessBlocked {
        harness,
        why: Blocked::LoginNeeded,
    };
    run.seed_daemon_events(at, [payment.clone()]);
    let config = tempfile::tempdir().unwrap();
    run.cx
        .update(|cx| x100_app::acknowledgement::remember(cx, config.path().into()));
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the first alert is in the sidebar", |vcx| {
        bounds(vcx, pending_orb("Orchard")).is_some()
    });
    click(&mut vcx, "project-orb-Orchard");
    let first = drawn_card(window, &mut vcx, id, "the first payment alert", |c| {
        open(c, "Harness")
    });
    let button = acknowledge_alert(&mut vcx, &first);
    pump_until(&mut vcx, "the first alert is acknowledged", |vcx| {
        bounds(vcx, button).is_none() && count(window, vcx, "Orchard") == 0
    });
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(other, cx));
    run.seed_daemon_events(at, [login.clone(), payment.clone()]);
    pump_until(
        &mut vcx,
        "the current payment block lights the orb after reconnect",
        |vcx| count(window, vcx, "Orchard") == 1 && bounds(vcx, pending_orb("Orchard")).is_some(),
    );
    click(&mut vcx, "project-orb-Orchard");
    let second = drawn_card(
        window,
        &mut vcx,
        id,
        "the unacknowledged payment card",
        |c| open(c, "Harness") && c.needs_attention,
    );
    assert_eq!(first.key, second.key);
    assert_eq!(first.waiting.since, second.waiting.since);
    assert_ne!(first.waiting.kind, second.waiting.kind);
    assert!(bounds(&mut vcx, button).is_some());
    assert!(
        vcx.read(|cx| session.read(cx).sent().iter().any(|(title, body)| {
            title == "Orchard · Harness" && body.contains("was refused for payment")
        }))
    );
    let down = bounds(&mut vcx, button).unwrap().center();
    vcx.simulate_mouse_down(down, gpui::MouseButton::Left, gpui::Modifiers::none());
    run.seed_daemon_events(at, [login, payment.clone()]);
    let latest = drawn_card(
        window,
        &mut vcx,
        id,
        "the same card has a newer occurrence",
        |c| c.key == second.key && c.waiting.kind != second.waiting.kind && c.needs_attention,
    );
    let up = bounds(&mut vcx, button).unwrap().center();
    vcx.simulate_mouse_up(up, gpui::MouseButton::Left, gpui::Modifiers::none());
    pump(&mut vcx);
    assert!(
        bounds(&mut vcx, button).is_some(),
        "an old press cannot acknowledge the new alert"
    );
    acknowledge_alert(&mut vcx, &latest);

    pause(&run, &client, id);
    let paused = drawn_card(
        window,
        &mut vcx,
        id,
        "an ordinary card before disconnect",
        |c| open(c, "Paused"),
    );
    run.seed_events(id, at, vec![(Actor::Builder, ProjectEvent::Resumed)]);
    pump_until(
        &mut vcx,
        "the same ordinary card is settled after reconnect",
        |vcx| {
            cards(window, vcx, id)
                .iter()
                .any(|c| c.key == paused.key && c.settled.is_some())
                && bounds(vcx, leak(paused.button(Act::Resume))).is_none()
        },
    );
    run.seed_daemon_events(at, [DaemonEvent::HarnessUnblocked { harness }]);
    pump_until(
        &mut vcx,
        "the first harness card now shows how it cleared",
        |vcx| {
            count(window, vcx, "Orchard") == 0
                && cards(window, vcx, id).iter().any(|c| {
                    c.key == first.key && c.settled.as_ref().is_some_and(|s| s.contains("Cleared"))
                })
        },
    );
    run.seed_daemon_events(at, [payment]);
    pump_until(
        &mut vcx,
        "a fresh payment occurrence lights the orb",
        |vcx| count(window, vcx, "Orchard") == 1,
    );
    click(&mut vcx, "project-orb-Orchard");
    let fresh = drawn_card(
        window,
        &mut vcx,
        id,
        "the fresh harness card has a button",
        |c| open(c, "Harness") && c.needs_attention,
    );
    assert_ne!(fresh.key, first.key);
    assert_ne!(fresh.waiting.kind, second.waiting.kind);
    assert!(bounds(&mut vcx, leak(format!("{}-acknowledge", fresh.selector()))).is_some());
}

#[test]
fn repeated_payment_keeps_the_acknowledgement_and_live_reason_changes_renew_it() {
    use x100_core::harness::{Blocked, PAYMENT_REFUSED_WAIT};

    let refused = REFUSED.replace("key_refused", "payment_refused");
    let mut run = Run::scripted(&refused);
    let client = run.client();
    let id = new_project(&run, &client, "Orchard");
    let sent: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let noted = Arc::clone(&sent);
    let (window, mut vcx) = run.open_noting(
        client.clone(),
        Arc::new(move |title, body| noted.lock().unwrap().push((title, body))),
    );
    vcx.deactivate_window();
    pump(&mut vcx);
    run.rt
        .block_on(client.send_chat(id, "Hello.", vec![], None))
        .unwrap();
    pump_until(&mut vcx, "the payment orb", |vcx| {
        bounds(vcx, pending_orb("Orchard")).is_some()
    });
    click(&mut vcx, "project-orb-Orchard");
    let first = drawn_card(window, &mut vcx, id, "the first payment alert", |c| {
        open(c, "Harness")
    });
    let WaitingKind::Harness { harness, .. } = first.waiting.kind else {
        panic!("expected a harness alert");
    };
    assert!(first.title.contains("if the project allows any"));
    let at = first.waiting.since;
    acknowledge_alert(&mut vcx, &first);
    vcx.deactivate_window();
    pump(&mut vcx);
    run.at(&client, at + PAYMENT_REFUSED_WAIT);
    pump_for(
        &mut vcx,
        &client,
        ("the same reason was retried", WAIT),
        |s| {
            let project = s.projects.get(&id)?;
            (project.leases().count() >= 2 && project.leases().all(|l| !l.state.is_live()))
                .then_some(())
        },
    );
    let retried = drawn_card(
        window,
        &mut vcx,
        id,
        "the same payment alert stays acknowledged",
        |c| c.key == first.key && c.acknowledged,
    );
    assert_eq!(retried.waiting.kind, first.waiting.kind);
    assert_eq!(
        sent.lock()
            .unwrap()
            .iter()
            .filter(|(title, _)| title == "Orchard · Harness")
            .count(),
        1,
        "a retry sends no notification"
    );

    run.daemon.replace_script("fake.toml", REFUSED);
    let key_retry = at + PAYMENT_REFUSED_WAIT * 2;
    run.at(&client, key_retry);
    pump_for(
        &mut vcx,
        &client,
        ("the live retry fails with a different reason", WAIT),
        |s| (s.daemon.is_blocked(harness)?.why == Blocked::KeyRefused).then_some(()),
    );
    run.at(&client, key_retry);
    pump_until(
        &mut vcx,
        "the changed reason is visible and needs attention",
        |vcx| {
            cards(window, vcx, id)
                .iter()
                .any(|c| c.needs_attention && c.title.contains("still refuses its key"))
        },
    );
    click(&mut vcx, "project-orb-Orchard");
    let changed = drawn_card(
        window,
        &mut vcx,
        id,
        "the new reason has its own button",
        |c| c.needs_attention && c.title.contains("still refuses its key"),
    );
    acknowledge_alert(&mut vcx, &changed);
    vcx.deactivate_window();
    pump(&mut vcx);

    run.daemon.replace_script("fake.toml", &refused);
    run.at(&client, at + PAYMENT_REFUSED_WAIT * 3);
    pump_until(&mut vcx, "payment again needs attention", |vcx| {
        cards(window, vcx, id).iter().any(|c| {
            open(c, "Harness") && c.needs_attention && c.title.contains("was refused for payment")
        })
    });
    let again = cards(window, &mut vcx, id)
        .into_iter()
        .find(|c| open(c, "Harness") && c.needs_attention)
        .unwrap();
    assert_ne!(again.waiting.kind, first.waiting.kind);
    assert_ne!(again.waiting.kind, changed.waiting.kind);
    let sent = sent.lock().unwrap();
    let harness_notices: Vec<_> = sent
        .iter()
        .filter(|(t, _)| t == "Orchard · Harness")
        .map(|(_, body)| body.as_str())
        .collect();
    assert_eq!(harness_notices.len(), 3, "{sent:?}");
    assert!(harness_notices[0].contains("was refused for payment"));
    assert!(harness_notices[1].contains("still refuses its key"));
    assert!(harness_notices[2].contains("was refused for payment"));
}

#[test]
fn an_acknowledged_login_alert_keeps_its_occurrence_when_the_project_switches_connections() {
    use x100_core::event::DaemonEvent;
    use x100_core::harness::{Blocked, Login};
    use x100_core::id::HarnessId;
    use x100_core::project::SettingChange;
    use x100_proto::ChangeProjectSetting;

    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let orchard = project(&run, &client, "Orchard");
    let meadow = project(&run, &client, "Meadow");
    let connection = client.with_state(|s| s.daemon.harnesses().next().unwrap().clone());
    let [first, second] = [1, 2].map(HarnessId::from_u128);
    let at = START + std::time::Duration::from_secs(5);
    run.seed_daemon_events(
        at,
        [first, second].map(|id| {
            DaemonEvent::HarnessAdded(x100_core::harness::Harness {
                id,
                login: Some(Login("/test/shared-login".into())),
                ..connection.clone()
            })
        }),
    );
    run.rt
        .block_on(client.wait_for(WAIT, |s| s.daemon.harness(second).map(|_| ())))
        .expect("the shared connections are registered");
    let allow = |rt: &tokio::runtime::Runtime, project, harness, allowed| {
        rt.block_on(client.request(ChangeProjectSetting {
            project,
            change: SettingChange::Allow { harness, allowed },
        }))
        .unwrap();
    };
    for project in [orchard, meadow] {
        for harness in [first, second] {
            allow(&run.rt, project, harness, true);
        }
    }
    let (window, mut vcx) = run.open(client.clone());
    vcx.deactivate_window();
    pump(&mut vcx);
    let payment = |harness| DaemonEvent::HarnessBlocked {
        harness,
        why: Blocked::PaymentRefused,
    };
    run.seed_daemon_events(at, [payment(first), payment(second)]);
    pump_until(&mut vcx, "both projects show the block", |vcx| {
        count(window, vcx, "Orchard") == 1 && count(window, vcx, "Meadow") == 1
    });
    click(&mut vcx, "project-orb-Orchard");
    let open_on = |card: &CardShown, id| {
        open(card, "Harness")
            && matches!(card.waiting.kind, WaitingKind::Harness { harness, .. } if harness == id)
    };
    let initial = drawn_card(window, &mut vcx, orchard, "the first connection", |c| {
        open_on(c, first)
    });
    acknowledge_alert(&mut vcx, &initial);
    vcx.deactivate_window();
    let dbg_until = std::time::Instant::now() + WAIT;
    let dbg_started = std::time::Instant::now();
    loop {
        pump(&mut vcx);
        if count(window, &mut vcx, "Orchard") == 0 && count(window, &mut vcx, "Meadow") == 1 {
            eprintln!("DBG ok after {:?}", dbg_started.elapsed());
            break;
        }
        if std::time::Instant::now() > dbg_until {
            eprintln!("DBG TIMEOUT only-orchard-acknowledged");
            for (name, id) in [("Orchard", orchard), ("Meadow", meadow)] {
                eprintln!("DBG {name} count={} cards={:#?}", count(window, &mut vcx, name), cards(window, &mut vcx, id));
            }
            let sent = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).sent().to_vec());
            eprintln!("DBG sent={sent:?}");
            client.with_state(|s| {
                eprintln!("DBG blocked={:?}", s.daemon.blocked().collect::<Vec<_>>());
                for (name, id) in [("Orchard", orchard), ("Meadow", meadow)] {
                    let p = &s.projects[&id];
                    eprintln!("DBG {name} waiting={:#?}", x100_client::waiting::open(p, &s.daemon));
                }
            });
            panic!("timed out waiting until only Orchard is acknowledged");
        }
    }
    for project in [orchard, meadow] {
        allow(&run.rt, project, first, false);
    }
    let switched = drawn_card(window, &mut vcx, orchard, "the second connection", |c| {
        open_on(c, second)
    });
    assert!(switched.acknowledged);
    assert_eq!(
        switched.waiting.kind.harness_occurrence(),
        initial.waiting.kind.harness_occurrence()
    );
    assert_eq!(count(window, &mut vcx, "Orchard"), 0);
    assert_eq!(count(window, &mut vcx, "Meadow"), 1);
    let notifications = |vcx: &mut VisualTestContext, title: &str| {
        vcx.read(|cx| {
            window
                .read(cx)
                .unwrap()
                .session()
                .read(cx)
                .sent()
                .iter()
                .filter(|(sent, _)| sent == title)
                .count()
        })
    };
    assert_eq!(notifications(&mut vcx, "Orchard · Harness"), 1);
    assert_eq!(notifications(&mut vcx, "Meadow · Harness"), 1);
    allow(&run.rt, meadow, second, false);
    pump_until(&mut vcx, "Meadow disallows the blocked login", |vcx| {
        count(window, vcx, "Meadow") == 0
    });
    allow(&run.rt, meadow, second, true);
    pump_until(&mut vcx, "the same Meadow alert is visible again", |vcx| {
        count(window, vcx, "Meadow") == 1
    });
    assert_eq!(notifications(&mut vcx, "Meadow · Harness"), 1);

    run.seed_daemon_events(
        at,
        [
            DaemonEvent::HarnessUnblocked { harness: first },
            DaemonEvent::HarnessUnblocked { harness: second },
            payment(second),
        ],
    );
    let recurrence = drawn_card(window, &mut vcx, orchard, "the login blocks again", |c| {
        open_on(c, second) && c.needs_attention
    });
    assert_ne!(
        recurrence.waiting.kind.harness_occurrence(),
        switched.waiting.kind.harness_occurrence()
    );
    assert_eq!(notifications(&mut vcx, "Orchard · Harness"), 2);
    assert_eq!(notifications(&mut vcx, "Meadow · Harness"), 2);
}

#[test]
fn the_project_and_chat_spinners_appear_only_during_work_and_vanish_while_warm() {
    let script = SCRIPT.replace(
        "steps = [{ text = \"Noted.\" }]",
        "steps = [{ sleep_ms = 2500 }, { text = \"Noted.\" }]",
    );
    assert_ne!(script, SCRIPT);
    let mut run = Run::scripted(&script);
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Orchard".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the project starts inactive", |vcx| {
        bounds(vcx, "project-Orchard").is_some() && bounds(vcx, "project-orb-Orchard").is_none()
    });
    click(&mut vcx, "project-Orchard");
    run.rt
        .block_on(client.send_chat(project, "Work.", vec![], None))
        .unwrap();
    pump_until(&mut vcx, "both spinners show work", |vcx| {
        bounds(vcx, "project-status-Working-Orchard").is_some()
            && bounds(vcx, "lead-status-Working").is_some()
    });
    pump_until(&mut vcx, "both spinners disappear after the turn", |vcx| {
        bounds(vcx, "project-Orchard").is_some()
            && bounds(vcx, "project-orb-Orchard").is_none()
            && bounds(vcx, "lead-orb").is_some()
            && bounds(vcx, "lead-status-Working").is_none()
            && bounds(vcx, "lead-status-Stuck").is_none()
            && bounds(vcx, "lead-status-Inactive").is_none()
    });
    assert!(
        client
            .project(project)
            .unwrap()
            .leases()
            .any(|l| l.state == x100_core::run::LeaseState::Warm)
    );
    assert_eq!(count(window, &mut vcx, "Orchard"), 0);
    let lead = client.project(project).unwrap().project().unwrap().lead;
    let listed = run
        .rt
        .block_on(client.request(x100_proto::ListThreads {
            project,
            agent: Some(lead),
            task: None,
        }))
        .unwrap();
    let info = listed.threads.iter().find(|t| !t.key.is_child()).unwrap();
    let header = client.with_state(|s| {
        x100_client::thread_view::header(&s.projects[&project], &s.daemon, info, None)
    });
    assert!(header.model.contains("fake-small"));
    assert_eq!(header.status, "waiting");
    pump_until(&mut vcx, "the lead header has the warm connection", |vcx| {
        vcx.read(|cx| {
            window
                .read(cx)
                .unwrap()
                .project(project)
                .unwrap()
                .chat
                .read(cx)
                .thread()
                .and_then(|pane| pane.read(cx).title_text(cx))
                == Some(header.line())
        })
    });
    icon_with_tip(
        &mut vcx,
        "lead-orb",
        &format!("Inactive · {} · {}", header.model, header.status),
    );
}

#[test]
fn a_card_in_a_project_the_builder_has_not_written_to_is_drawn_in_its_chat() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let fresh = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Fresh".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    pause(&run, &client, fresh);
    let (window, mut vcx) = run.open(client.clone());
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(fresh, cx));
    drawn_card(
        window,
        &mut vcx,
        fresh,
        "the pause card in a chat not yet begun",
        |c| open(c, "Paused"),
    );
    assert_eq!(count(window, &mut vcx, "Fresh"), 1);
}
