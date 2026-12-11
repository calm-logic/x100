mod common;

use std::sync::{Arc, Mutex};

use common::*;
use gpui::{VisualTestContext, WindowHandle};
use x100_app::agents::CardShown;
use x100_app::shell::Shell;
use x100_app::tabs::Tab;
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
  { call = { post = { to = "lead", text = "Which one?", attachments = [] } }, save = "q" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Asked.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "\nCARRY ON" }
steps = [
  { call = { post = { to = "lead", text = "Carrying on.", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Started.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "\nASK" }
steps = [
  { call = { post = { to = "lead", text = "Forest greens or ocean blues?", question = { header = "Palette", options = [ { label = "Forest", description = "Greens", recommended = true }, { label = "Ocean", description = "Blues" } ] }, attachments = [] } } },
]

[[turn]]
repeat = true
steps = [{ call = { post = { to = "lead", text = "Noted.", attachments = [] } } }]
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

fn badge(name: &str) -> &'static str {
    leak(format!("project-open-{name}"))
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
        assert!(bounds(&mut vcx, badge(name)).is_none(), "no number shows");
    }
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(orchard, cx));
    vcx.update(|window, _| window.activate_window());
    pump(&mut vcx);

    pause(&run, &client, meadow);
    pump_until(&mut vcx, "Meadow's row counts its pause", |vcx| {
        count(window, vcx, "Meadow") == 1 && bounds(vcx, badge("Meadow")).is_some()
    });
    assert!(bounds(&mut vcx, badge("Orchard")).is_none());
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
        count(window, vcx, "Meadow") == 0 && bounds(vcx, badge("Meadow")).is_none()
    });
    pause(&run, &client, meadow);
    pump_until(&mut vcx, "Meadow is paused again", |vcx| {
        count(window, vcx, "Meadow") == 1
    });
    assert_eq!(sent.lock().unwrap().len(), 2, "notifications are off");

    click(&mut vcx, badge("Meadow"));
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected()),
        Some(meadow),
        "the number opens its project"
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
    pump_until(&mut vcx, "Meadow's number goes", |vcx| {
        count(window, vcx, "Meadow") == 0 && bounds(vcx, badge("Meadow")).is_none()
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
fn raise_the_budget_on_a_budget_card_opens_the_budget_tab_and_raising_it_settles_the_card() {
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
        open(c, "Budget reached")
    });
    assert_eq!(card.acts, vec![Act::RaiseBudget]);
    let main = vcx.read(|cx| window.read(cx).unwrap().project(id).unwrap().main.clone());
    assert_ne!(vcx.read(|cx| main.read(cx).open_tab()), Tab::Budget);

    click(&mut vcx, leak(card.button(Act::RaiseBudget)));
    pump_until(&mut vcx, "the Budget tab opens", |vcx| {
        vcx.read(|cx| main.read(cx).open_tab()) == Tab::Budget
    });
    assert!(
        bounds(&mut vcx, leak(card.button(Act::RaiseBudget))).is_some(),
        "opening the budget settles nothing"
    );
    assert!(
        cards(window, &mut vcx, id)
            .iter()
            .any(|c| open(c, "Budget reached"))
    );

    run.rt
        .block_on(client.request(x100_proto::ChangeProjectSetting {
            project: id,
            change: SettingChange::Budget(Money::from_dollars(50)),
        }))
        .unwrap();
    let settled = drawn_card(window, &mut vcx, id, "the budget card is settled", |c| {
        c.key == card.key && c.settled.is_some()
    });
    assert!(
        settled
            .settled
            .as_deref()
            .is_some_and(|s| s.starts_with("Budget raised by you · ")),
        "{settled:?}"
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
fn a_rows_number_scrolls_the_lead_chat_to_the_oldest_open_card_or_shows_the_dock() {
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
        bounds(vcx, badge("Orchard")).is_some() && count(window, vcx, "Meadow") >= 1
    });
    click(&mut vcx, badge("Orchard"));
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

    click(&mut vcx, badge("Meadow"));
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
fn an_open_card_older_than_every_row_the_lead_chat_read_stays_and_the_count_reveals_it() {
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
        count(window, vcx, "Orchard") == 1 && bounds(vcx, badge("Orchard")).is_some()
    });
    click(&mut vcx, badge("Orchard"));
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
        "the count's click found its card"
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
fn a_rows_name_is_drawn_whole_beside_its_count_and_a_pause_is_its_dot() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let orchard = project(&run, &client, "Orchard");
    project(&run, &client, "Meadow");
    pause(&run, &client, orchard);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "Orchard's row counts its pause", |vcx| {
        count(window, vcx, "Orchard") == 1
            && bounds(vcx, badge("Orchard")).is_some()
            && bounds(vcx, "project-Meadow").is_some()
    });
    let pad = gpui::px(8.5);
    for name in ["Orchard", "Meadow"] {
        let shown = bounds(&mut vcx, leak(format!("project-name-{name}"))).unwrap();
        let needed = text_width(&mut vcx, name);
        assert!(
            shown.size.width >= needed,
            "{name} is cut: {shown:?} holds less than {needed:?}"
        );
    }

    let row = bounds(&mut vcx, "project-Orchard").unwrap();
    let dot = bounds(&mut vcx, "project-paused-Orchard").expect("the pause is the row's dot");
    let name = bounds(&mut vcx, "project-name-Orchard").unwrap();
    let number = bounds(&mut vcx, badge("Orchard")).unwrap();
    assert!(dot.right() <= name.left(), "the dot is before the name");
    assert!(
        name.right() <= number.left(),
        "the name ends before its count"
    );
    assert!(
        row.right() - number.right() <= pad,
        "the count is the row's last thing: {row:?} {number:?}"
    );

    let row = bounds(&mut vcx, "project-Meadow").unwrap();
    let name = bounds(&mut vcx, "project-name-Meadow").unwrap();
    assert!(bounds(&mut vcx, badge("Meadow")).is_none());
    assert!(bounds(&mut vcx, "project-dot-Meadow").is_some());
    assert!(
        row.right() - name.right() <= pad,
        "with nothing open, nothing follows the name: {row:?} {name:?}"
    );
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
fn a_refused_key_that_lasts_is_a_card_with_nothing_to_press_and_is_notified_once() {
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
        .block_on(client.wait_for(WAIT, |s| s.daemon.blocked().next().map(|(_, b)| b.since)))
        .expect("the harness is blocked");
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
    assert!(card.acts.is_empty(), "no button at all: {card:?}");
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
