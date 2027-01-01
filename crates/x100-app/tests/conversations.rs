mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle, px, size};
use x100_app::agents::{RunView, ThreadPane};
use x100_app::chat::{ChatView, Composer};
use x100_app::dock::DECIDE_AFTER;
use x100_app::shell::Shell;
use x100_app::tabs::{Open, Tab};
use x100_client::Client;
use x100_core::action::AskMeAbout;
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::{ChatTarget, Route};
use x100_core::project::SettingChange;
use x100_core::thread::ThreadKey;
use x100_proto::{ChangeProjectSetting, CreateProject, ProjectSource};

const SCRIPT: &str = r#"
[harness]
name = "fake-conversations"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Pick a header" }
steps = [
  { call = { ask = { text = "Which header fits the page?", header = "Header", options = [ { label = "Wide", description = "Across the page", recommended = true }, { label = "Narrow", description = "Over the text" } ] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Split the work" }
steps = [
  { call = { start_thread = { title = "Seed supplier", body = "Comparing the seed suppliers here." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Remind me" }
steps = [
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Water the beds." } } } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

const FIRST: &str = "Plan the garden";
const PLUS: &str = "new-conversation-Garden";
const PRIMARY: &str = "conversation-Garden-primary";
const DRAFT: &str = "conversation-Garden-new";

struct Garden {
    run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

fn unstarted() -> Garden {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let project = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: ProjectSource::New {
                    name: "Garden".into(),
                },
                settings: None,
            })
            .await
            .unwrap()
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .unwrap();
        client
            .request(ChangeProjectSetting {
                project,
                change: SettingChange::AskMeAbout(AskMeAbout::HighRiskOnly),
            })
            .await
            .unwrap();
        project
    });
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the composer is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });
    Garden {
        run,
        client,
        project,
        window,
        vcx,
    }
}

fn started() -> Garden {
    let mut garden = unstarted();
    garden.say(FIRST);
    garden.until_drawn(PRIMARY);
    garden
}

impl Garden {
    fn type_text(&mut self, text: &str) {
        self.vcx.simulate_input(text);
        pump(&mut self.vcx);
    }

    fn say(&mut self, text: &str) -> MessageId {
        self.type_text(text);
        let composer = self.composer();
        click(&mut self.vcx, "send");
        let said = self.stored(text);
        self.until_sent(&composer);
        said
    }

    fn until_sent(&mut self, composer: &Entity<Composer>) {
        pump_until(&mut self.vcx, "the send ends", |vcx| {
            !composer.read_with(vcx, |c, _| c.is_sending())
        });
    }

    fn stored(&mut self, body: &str) -> MessageId {
        let project = self.project;
        pump_for(
            &mut self.vcx,
            &self.client,
            ("the message is stored", WAIT),
            |s| {
                s.projects
                    .get(&project)?
                    .messages()
                    .find(|m| m.message.route == Route::BuilderToLead && m.message.body == body)
                    .map(|m| m.message.id)
            },
        )
    }

    fn until_drawn(&mut self, selector: &'static str) {
        pump_until(&mut self.vcx, selector, |vcx| {
            bounds(vcx, selector).is_some()
        });
    }

    fn until_active(&mut self, target: ChatTarget) {
        let (window, project) = (self.window, self.project);
        pump_until(&mut self.vcx, "the conversation is open", |vcx| {
            active(window, vcx, project) == target
        });
    }

    fn until_said(&mut self, words: &str) -> Vec<String> {
        let (window, project) = (self.window, self.project);
        let mut said = Vec::new();
        pump_until(&mut self.vcx, words, |vcx| {
            said = texts(window, vcx, project);
            said.iter().any(|text| text.contains(words))
        });
        said
    }

    fn active(&self) -> ChatTarget {
        active(self.window, &self.vcx, self.project)
    }

    fn targets(&self) -> Vec<ChatTarget> {
        let p = self.client.project(self.project).unwrap();
        p.conversations().iter().map(|c| c.target).collect()
    }

    fn composer(&self) -> Entity<Composer> {
        selected_composer(self.window, &self.vcx)
    }

    fn draft(&self) -> (String, Vec<String>) {
        let composer = self.composer();
        self.vcx.read(|cx| {
            let composer = composer.read(cx);
            let files = composer.attachments().iter().map(|f| f.name.clone());
            (composer.input_text(cx), files.collect())
        })
    }

    fn chat(&self) -> Entity<ChatView> {
        self.vcx.read(|cx| {
            let shell = self.window.read(cx).unwrap();
            shell.project(self.project).unwrap().chat.clone()
        })
    }

    fn pane(&self) -> Option<Entity<ThreadPane>> {
        self.chat().read_with(&self.vcx, |chat, _| chat.thread())
    }

    fn settle_dock(&mut self) {
        self.vcx.executor().advance_clock(DECIDE_AFTER * 2);
        pump(&mut self.vcx);
    }

    fn type_in_subagent_tab(&mut self, text: &str) -> Entity<Composer> {
        click(&mut self.vcx, "thread-input");
        self.type_text(text);
        let main = self.vcx.read(|cx| {
            let shell = self.window.read(cx).unwrap();
            shell.project(self.project).unwrap().main.clone()
        });
        let view: Entity<RunView> = main
            .read_with(&self.vcx, |main, _| main.shown_view())
            .expect("the subagent's tab");
        view.read_with(&self.vcx, |view, _| view.composer().clone())
    }

    fn send_from_another_client(&self, body: &str, target: ChatTarget) -> MessageId {
        self.run
            .rt
            .block_on(
                self.client
                    .send_chat_in(self.project, body, vec![], None, None, target),
            )
            .unwrap()
    }
}

fn active(window: WindowHandle<Shell>, vcx: &VisualTestContext, project: ProjectId) -> ChatTarget {
    vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        shell.project(project).unwrap().chat.read(cx).target(cx)
    })
}

fn texts(window: WindowHandle<Shell>, vcx: &VisualTestContext, project: ProjectId) -> Vec<String> {
    vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        let pane = shell.project(project).unwrap().chat.read(cx).thread();
        pane.map(|pane| pane.read(cx).items_shown(cx))
            .unwrap_or_default()
            .into_iter()
            .map(|item| item.text)
            .collect()
    })
}

fn right_click(vcx: &mut VisualTestContext, selector: &'static str) {
    let point = bounds(vcx, selector).unwrap().center();
    vcx.simulate_mouse_down(point, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.simulate_mouse_up(point, gpui::MouseButton::Right, gpui::Modifiers::none());
}
fn menu(vcx: &mut VisualTestContext, selector: &'static str) {
    right_click(vcx, selector);
    pump_until(vcx, "sidebar menu opens", |vcx| {
        bounds(vcx, "sidebar-menu").is_some()
    });
}
fn new_thread(vcx: &mut VisualTestContext) {
    menu(vcx, "project-Garden");
    click(vcx, "sidebar-new");
}

fn row(first: MessageId) -> &'static str {
    leak(format!("conversation-Garden-{first}"))
}

#[test]
fn the_first_message_starts_the_first_conversation_and_the_menu_starts_another_in_the_same_project()
{
    let mut g = unstarted();
    for absent in [PLUS, PRIMARY, DRAFT] {
        assert!(bounds(&mut g.vcx, absent).is_none(), "{absent} is drawn");
    }
    g.say(FIRST);
    g.until_drawn(PRIMARY);
    assert_eq!(g.active(), ChatTarget::Primary);
    assert_eq!(g.targets(), [ChatTarget::Primary]);
    g.until_said(FIRST);
    assert!(bounds(&mut g.vcx, PLUS).is_none());

    let main = |g: &Garden| {
        g.vcx.read(|cx| {
            let shell = g.window.read(cx).unwrap();
            shell.project(g.project).unwrap().main.clone()
        })
    };
    let before = main(&g);
    before.update(&mut g.vcx, |m, cx| m.follow(Open::Tab(Tab::Budget), cx));

    new_thread(&mut g.vcx);
    g.until_drawn(DRAFT);
    assert_eq!(g.active(), ChatTarget::New);
    assert_eq!(
        g.targets(),
        [ChatTarget::Primary],
        "nothing is stored before the first message"
    );
    let said = texts(g.window, &g.vcx, g.project);
    assert!(!said.iter().any(|t| t == FIRST), "{said:#?}");

    let first = g.say("Price the seeds");
    g.until_active(ChatTarget::Thread(first));
    g.until_drawn(row(first));
    assert!(bounds(&mut g.vcx, DRAFT).is_none());
    assert_eq!(
        g.targets(),
        [ChatTarget::Primary, ChatTarget::Thread(first)]
    );
    let said = g.until_said("Price the seeds");
    assert!(!said.iter().any(|t| t == FIRST), "{said:#?}");

    g.say("And the pots");
    assert_eq!(g.targets().len(), 2, "a second message joins its thread");

    click(&mut g.vcx, PRIMARY);
    assert_eq!(g.active(), ChatTarget::Primary);
    let said = g.until_said(FIRST);
    assert!(
        !said
            .iter()
            .any(|t| t == "Price the seeds" || t == "And the pots"),
        "{said:#?}"
    );
    assert_eq!(main(&g), before, "both conversations share one main panel");
    let tab = before.read_with(&g.vcx, |m, _| m.open_tab());
    assert_eq!(tab, Some(Tab::Budget));
}

#[test]
fn each_conversation_keeps_its_own_draft_and_files_and_they_share_the_model_pick() {
    let mut g = started();
    g.type_text("About the beds");
    let path = g.run.daemon.dir.path().join("notes.txt");
    std::fs::write(&path, "Keep these notes").unwrap();
    let composer = g.composer();
    composer.update(&mut g.vcx, |c, cx| c.attach(vec![path], cx));
    let kept = ("About the beds".to_owned(), vec!["notes.txt".to_owned()]);
    pump_until(&mut g.vcx, "the file is attached", |vcx| {
        vcx.read(|cx| composer.read(cx).attachments().len() == 1)
    });
    click(&mut g.vcx, "model-picker");
    click(&mut g.vcx, "model-option-fake-one");
    let picked = |g: &Garden| {
        let composer = g.composer();
        g.vcx
            .read(|cx| composer.read(cx).model_selection().model.clone())
    };
    let model = picked(&g);
    assert!(model.is_some(), "a model is picked");

    new_thread(&mut g.vcx);
    assert_eq!(g.draft(), (String::new(), vec![]));
    assert_eq!(picked(&g), model);
    g.type_text("About the pond");

    click(&mut g.vcx, PRIMARY);
    assert_eq!(g.draft(), kept);
    new_thread(&mut g.vcx);
    assert_eq!(g.draft(), ("About the pond".to_owned(), vec![]));

    click(&mut g.vcx, "send");
    let first = g.stored("About the pond");
    g.until_active(ChatTarget::Thread(first));
    let composer = g.composer();
    g.until_sent(&composer);
    assert_eq!(g.draft(), (String::new(), vec![]));
    click(&mut g.vcx, PRIMARY);
    assert_eq!(g.draft(), kept);
}

#[test]
fn a_new_conversation_keeps_words_typed_while_its_first_message_is_sent() {
    let mut g = started();
    new_thread(&mut g.vcx);
    let composer = g.composer();
    composer.update(&mut g.vcx, |c, cx| {
        c.set_text("Price the seeds", cx);
        c.send(cx);
        c.set_text("Price the seeds and the pots", cx);
    });
    let first = g.stored("Price the seeds");
    g.until_active(ChatTarget::Thread(first));
    g.until_sent(&composer);
    assert_eq!(g.draft().0, "Price the seeds and the pots");

    new_thread(&mut g.vcx);
    assert_eq!(g.active(), ChatTarget::New);
    assert_eq!(g.draft(), (String::new(), vec![]));
}

#[test]
fn a_first_message_stored_after_the_builder_left_does_not_pull_them_back() {
    let mut g = started();
    g.type_text("Still on the beds");
    new_thread(&mut g.vcx);
    let (composer, project) = (g.composer(), g.project);
    let session = g
        .vcx
        .read(|cx| g.window.read(cx).unwrap().session().clone());
    g.vcx.update(|_, cx| {
        composer.update(cx, |c, cx| {
            c.set_text("Price the seeds", cx);
            c.send(cx);
            c.set_text("Price the seeds and the pots", cx);
        });
        session.update(cx, |s, cx| {
            assert!(s.select_conversation(project, ChatTarget::Primary, cx));
        });
    });
    let first = g.stored("Price the seeds");
    g.until_drawn(row(first));
    g.until_sent(&composer);
    assert_eq!(g.active(), ChatTarget::Primary);
    assert_eq!(g.draft().0, "Still on the beds");

    click(&mut g.vcx, row(first));
    assert_eq!(g.active(), ChatTarget::Thread(first));
    assert_eq!(g.draft().0, "Price the seeds and the pots");
    new_thread(&mut g.vcx);
    assert_eq!(g.draft(), (String::new(), vec![]));
}

#[test]
fn a_conversation_that_is_not_in_the_project_is_not_opened() {
    let mut g = started();
    let session = g
        .vcx
        .read(|cx| g.window.read(cx).unwrap().session().clone());
    let project = g.project;
    let gone = ChatTarget::Thread(MessageId::from_u128(0x90e));
    let opened = session.update(&mut g.vcx, |s, cx| s.select_conversation(project, gone, cx));
    pump(&mut g.vcx);
    assert!(!opened);
    assert_eq!(g.active(), ChatTarget::Primary);
    g.until_said(FIRST);
}

#[test]
fn a_thread_an_agent_starts_is_listed_without_taking_the_draft_and_opens_from_its_row() {
    let mut g = started();
    g.type_text("Half a");
    g.send_from_another_client("Split the work", ChatTarget::Primary);
    let project = g.project;
    let thread = pump_for(
        &mut g.vcx,
        &g.client,
        ("the agent starts a thread", WAIT),
        |s| {
            let begun = s.projects.get(&project)?.conversations();
            begun.into_iter().find_map(|c| match c.target {
                ChatTarget::Thread(first) if c.title.contains("Seed supplier") => Some(first),
                _ => None,
            })
        },
    );
    g.until_drawn(row(thread));
    assert_eq!(g.active(), ChatTarget::Primary);
    g.type_text(" thought");
    assert_eq!(g.draft().0, "Half a thought");

    click(&mut g.vcx, row(thread));
    assert_eq!(g.active(), ChatTarget::Thread(thread));
    let said = g.until_said("Comparing the seed suppliers here.");
    assert!(
        said.iter()
            .any(|s| s == "Comparing the seed suppliers here.")
    );
    assert!(!said.iter().any(|t| t == FIRST), "{said:#?}");
    assert_eq!(g.draft(), (String::new(), vec![]));
    g.say("Use the cheapest");
    assert_eq!(
        g.targets(),
        [ChatTarget::Primary, ChatTarget::Thread(thread)]
    );
    click(&mut g.vcx, PRIMARY);
    assert_eq!(g.draft().0, "Half a thought");
}

#[test]
fn the_orb_opens_the_conversation_that_asked_and_its_answer_stays_there() {
    let mut g = started();
    g.type_text("Still on the beds");
    let first = g.send_from_another_client("Pick a header", ChatTarget::New);
    let thread = ChatTarget::Thread(first);
    let project = g.project;
    let question = pump_for(
        &mut g.vcx,
        &g.client,
        ("the question is asked", WAIT),
        |s| {
            let asked = s.projects.get(&project)?.open_questions().next()?;
            Some(asked.message.id)
        },
    );
    g.until_drawn("project-status-Stuck-Garden");
    assert_eq!(g.active(), ChatTarget::Primary);
    assert!(
        bounds(&mut g.vcx, "dock").is_none(),
        "the question belongs to the other conversation"
    );

    click(&mut g.vcx, "project-orb-Garden");
    assert_eq!(g.active(), thread);
    g.until_drawn(leak(format!("dock-item-{question}")));
    click(&mut g.vcx, "question-option-2");
    let answer = g.stored("Narrow");
    let p = g.client.project(project).unwrap();
    assert_eq!(
        p.message(answer).unwrap().message.in_reply_to,
        Some(question)
    );
    assert_eq!(p.message_target(answer), thread);
    g.until_drawn("answered");
    g.until_drawn("answers: Which header fits the page?");
    assert!(bounds(&mut g.vcx, "dock").is_none());

    click(&mut g.vcx, PRIMARY);
    let said = g.until_said(FIRST);
    assert!(
        !said
            .iter()
            .any(|t| t == "Narrow" || t.contains("Which header")),
        "{said:#?}"
    );
    assert_eq!(g.draft().0, "Still on the beds");
}

#[test]
fn a_compact_window_starts_and_switches_conversations_from_its_projects_pane() {
    let mut g = started();
    g.vcx.simulate_resize(size(px(600.), px(800.)));
    pump(&mut g.vcx);
    g.type_text("Beds");
    click(&mut g.vcx, "pane-projects");
    new_thread(&mut g.vcx);
    g.until_drawn("chat-panel");
    assert!(bounds(&mut g.vcx, "project-list").is_none());
    let first = g.say("Price the seeds");
    g.until_active(ChatTarget::Thread(first));

    click(&mut g.vcx, "pane-projects");
    click(&mut g.vcx, PRIMARY);
    assert!(bounds(&mut g.vcx, "project-list").is_none());
    g.type_text(" first");
    assert_eq!(g.draft().0, "Beds first");

    click(&mut g.vcx, "pane-projects");
    g.until_drawn(row(first));
    click(&mut g.vcx, row(first));
    assert_eq!(g.active(), ChatTarget::Thread(first));
    g.until_said("Price the seeds");
}

#[test]
fn a_digit_right_after_returning_to_a_conversation_does_not_answer_its_unseen_question() {
    let mut g = started();
    let first = g.send_from_another_client("Price the seeds", ChatTarget::New);
    g.until_drawn(row(first));
    click(&mut g.vcx, row(first));
    click(&mut g.vcx, PRIMARY);
    g.send_from_another_client("Pick a header", ChatTarget::Thread(first));
    let project = g.project;
    let question = pump_for(
        &mut g.vcx,
        &g.client,
        ("the question is asked", WAIT),
        |s| {
            let asked = s.projects.get(&project)?.open_questions().next()?;
            Some(asked.message.id)
        },
    );
    g.settle_dock();
    assert!(bounds(&mut g.vcx, "dock").is_none());

    click(&mut g.vcx, row(first));
    assert!(bounds(&mut g.vcx, leak(format!("dock-item-{question}"))).is_some());
    press(&mut g.vcx, "1");
    std::thread::sleep(std::time::Duration::from_millis(200));
    pump(&mut g.vcx);
    let p = g.client.project(project).unwrap();
    assert_eq!(p.open_questions().count(), 1, "the card only just appeared");

    g.settle_dock();
    press(&mut g.vcx, "1");
    let answer = g.stored("Wide");
    let p = g.client.project(project).unwrap();
    assert_eq!(
        p.message(answer).unwrap().message.in_reply_to,
        Some(question)
    );
}

#[test]
fn alt_y_right_after_switching_conversations_does_not_approve_the_card_there() {
    let mut g = started();
    let project = g.project;
    g.run
        .rt
        .block_on(g.client.request(ChangeProjectSetting {
            project,
            change: SettingChange::AskMeAbout(AskMeAbout::EveryDecision),
        }))
        .unwrap();
    let first = g.send_from_another_client("Price the seeds", ChatTarget::New);
    g.until_drawn(row(first));
    click(&mut g.vcx, row(first));
    click(&mut g.vcx, PRIMARY);
    g.send_from_another_client("Remind me", ChatTarget::Thread(first));
    pump_for(&mut g.vcx, &g.client, ("the action is held", WAIT), |s| {
        s.projects.get(&project)?.held_actions().next().map(|_| ())
    });
    g.settle_dock();

    click(&mut g.vcx, row(first));
    assert!(bounds(&mut g.vcx, "dock-kind-approval").is_some());
    press(&mut g.vcx, "alt-y");
    std::thread::sleep(std::time::Duration::from_millis(200));
    pump(&mut g.vcx);
    let p = g.client.project(project).unwrap();
    assert_eq!(p.held_actions().count(), 1, "the chat only just opened");

    g.vcx.simulate_resize(size(px(600.), px(800.)));
    pump(&mut g.vcx);
    click(&mut g.vcx, "pane-tabs");
    g.settle_dock();
    click(&mut g.vcx, "pane-lead");
    press(&mut g.vcx, "alt-y");
    pump(&mut g.vcx);
    assert_eq!(g.client.project(project).unwrap().held_actions().count(), 1);
    g.settle_dock();
    press(&mut g.vcx, "alt-y");
    pump_for(
        &mut g.vcx,
        &g.client,
        ("the action is approved", WAIT),
        |s| {
            let held = s.projects.get(&project)?.held_actions().count();
            (held == 0).then_some(())
        },
    );
}

#[test]
fn a_subagent_tabs_draft_and_file_go_to_the_conversation_they_were_started_in() {
    let mut g = started();
    let other = g.send_from_another_client("Price the seeds", ChatTarget::New);
    g.until_drawn(row(other));
    open_child(&mut g);
    let composer = g.type_in_subagent_tab("Dig the beds deeper");
    let path = g.run.daemon.dir.path().join("depth.txt");
    std::fs::write(&path, "40 cm").unwrap();
    composer.update(&mut g.vcx, |c, cx| c.attach(vec![path], cx));
    pump_until(&mut g.vcx, "the file is attached", |vcx| {
        composer.read_with(vcx, |c, _| c.attachments().len() == 1)
    });

    let kept = "run-destination: To parent in \u{201c}Plan the garden\u{201d}";
    click(&mut g.vcx, row(other));
    g.until_drawn(kept);
    click(&mut g.vcx, PRIMARY);
    g.until_drawn("run-destination: To parent");
    click(&mut g.vcx, row(other));
    g.until_drawn(kept);

    click(&mut g.vcx, "thread-send");
    let sent = g.stored("Dig the beds deeper");
    g.until_sent(&composer);
    let p = g.client.project(g.project).unwrap();
    assert_eq!(p.message_target(sent), ChatTarget::Primary);
    assert_eq!(p.message(sent).unwrap().message.attachments.len(), 1);
    assert_eq!(g.active(), ChatTarget::Thread(other));

    g.until_drawn("run-destination: To parent");
    g.type_in_subagent_tab("Buy the cheap seeds");
    click(&mut g.vcx, "thread-send");
    let sent = g.stored("Buy the cheap seeds");
    let p = g.client.project(g.project).unwrap();
    assert_eq!(
        p.message_target(sent),
        ChatTarget::Thread(other),
        "an empty box follows the open conversation"
    );
}

#[test]
fn every_conversation_of_a_project_is_drawn_by_one_live_thread() {
    let mut g = started();
    let other = g.send_from_another_client("Price the seeds", ChatTarget::New);
    g.until_drawn(row(other));
    let (primary, pane) = (g.chat(), g.pane());
    assert!(pane.is_some());

    for selector in [row(other), PLUS] {
        if selector == PLUS {
            new_thread(&mut g.vcx);
        } else {
            click(&mut g.vcx, selector);
        }
        assert_ne!(g.chat(), primary);
        assert_eq!(g.pane(), pane, "{selector} follows the lead a second time");
        let hidden = primary.read_with(&g.vcx, |chat, _| chat.thread());
        assert!(hidden.is_none(), "a hidden conversation follows the lead");
    }
    g.send_from_another_client("Water the beds", ChatTarget::Primary);
    click(&mut g.vcx, PRIMARY);
    assert_eq!(g.pane(), pane);
    let said = g.until_said("Water the beds");
    assert!(!said.iter().any(|t| t == "Price the seeds"), "{said:#?}");
}

#[test]
fn a_conversation_keeps_its_scroll_and_its_selected_text_while_another_is_open() {
    let mut g = started();
    let lines = "A long line about the beds.\n".repeat(30);
    for n in 1..=4 {
        g.send_from_another_client(&format!("Note {n}.\n{lines}"), ChatTarget::Primary);
    }
    let other = g.send_from_another_client("Price the seeds", ChatTarget::New);
    g.until_drawn(row(other));
    g.until_said("Note 4.");
    g.run.settle(&g.client, g.project);
    pump(&mut g.vcx);
    let project = g.client.project(g.project).unwrap();
    let first = project
        .messages()
        .find(|m| m.message.body == FIRST)
        .unwrap()
        .message
        .id;
    let post = leak(format!("post-message:{first}"));
    pump_until_drawn_scrolling_up(&mut g.vcx, "thread-list-chat", post);
    let at = bounds(&mut g.vcx, post).unwrap();
    let word = gpui::point(at.left() + px(20.), at.top() + px(8.));
    g.vcx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: word,
        modifiers: gpui::Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    g.vcx.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Left,
        position: word,
        modifiers: gpui::Modifiers::none(),
        click_count: 2,
    });
    let selected = |g: &mut Garden| {
        g.vcx
            .update(|window, cx| x100_app::select::selected_text(window, cx))
    };
    let chosen = selected(&mut g);
    assert!(chosen.is_some(), "a word is selected");

    let session = g
        .vcx
        .read(|cx| g.window.read(cx).unwrap().session().clone());
    let id = g.project;
    for target in [ChatTarget::Thread(other), ChatTarget::Primary] {
        session.update(&mut g.vcx, |s, cx| s.select_conversation(id, target, cx));
        pump(&mut g.vcx);
        assert_eq!(g.active(), target);
    }
    assert_eq!(bounds(&mut g.vcx, post), Some(at));
    assert_eq!(selected(&mut g), chosen);
}

fn open_child(g: &mut Garden) {
    let p = g.client.project(g.project).unwrap();
    let lead = p.project().unwrap().lead;
    let run = p.latest_run(lead).unwrap().run.id;
    let child = ThreadKey::run(lead, run).child("toolu_beds");
    g.vcx
        .read(|cx| {
            let shell = g.window.read(cx).unwrap();
            shell.project(g.project).unwrap().main.clone()
        })
        .update(&mut g.vcx, |m, cx| m.follow(Open::Run(child), cx));
    g.until_drawn("run-destination: To parent");
}

#[test]
fn two_composers_start_only_one_conversation() {
    let mut g = started();
    new_thread(&mut g.vcx);
    open_child(&mut g);
    let child = g.type_in_subagent_tab("Add the pots too");
    let lead = g.composer();
    g.vcx.update(|_, cx| {
        lead.update(cx, |c, cx| {
            c.set_text("Price the seeds", cx);
            c.send(cx);
        });
        child.update(cx, |c, cx| c.send(cx));
    });
    let seeds = g.stored("Price the seeds");
    let pots = g.stored("Add the pots too");
    g.until_sent(&lead);
    g.until_sent(&child);
    let p = g.client.project(g.project).unwrap();
    assert_eq!(p.conversations().len(), 2);
    assert_eq!(p.message_target(seeds), p.message_target(pots));
    assert_ne!(p.message_target(seeds), ChatTarget::Primary);
}

#[test]
fn pasted_images_follow_the_draft_and_can_be_removed_from_the_preview() {
    let mut g = started();
    g.type_text("Look ");
    let composer = g.composer();
    for n in 1..=2 {
        g.vcx.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                include_bytes!("../assets/providers/claude.png").to_vec(),
            )))
        });
        if n == 1 {
            g.vcx.simulate_keystrokes("ctrl-v");
        } else {
            right_click(&mut g.vcx, "composer-input");
            g.until_drawn("paste-menu");
            click(&mut g.vcx, "paste-menu");
        }
        pump_until(&mut g.vcx, "image uploaded", |vcx| {
            composer.read_with(vcx, |c, _| c.attachments().len() == 1)
        });
        let id = composer.read_with(&g.vcx, |c, _| c.attachments()[0].id);
        assert_eq!(
            g.draft(),
            (
                format!("Look <image-{n}.png>"),
                vec![format!("image-{n}.png")]
            )
        );
        click(&mut g.vcx, leak(format!("detach-{id}")));
        assert_eq!(g.draft(), ("Look ".into(), vec![]));
    }
}

#[test]
fn a_fork_has_a_link_back_and_removal_requires_confirmation() {
    let mut g = started();
    g.until_said("Noted.");
    let (builder, reply) = g.pane().unwrap().read_with(&g.vcx, |pane, cx| {
        let rows = pane.items_shown(cx);
        let index = |text: &str| rows.iter().position(|r| r.text == text).unwrap();
        (index(FIRST), index("Noted."))
    });
    let chat = bounds(&mut g.vcx, "thread-list-chat").unwrap();
    for i in [builder, reply] {
        let row = bounds(&mut g.vcx, leak(format!("hover-row-{i}"))).unwrap();
        assert!(bounds(&mut g.vcx, leak(format!("hover-time-{i}"))).is_some());
        assert!(bounds(&mut g.vcx, leak(format!("hover-copy-{i}"))).is_some());
        if i == builder {
            assert!(row.center().x > chat.center().x);
            assert!(bounds(&mut g.vcx, leak(format!("fork-{i}"))).is_none());
        } else {
            assert!(row.center().x < chat.center().x);
        }
    }
    click(&mut g.vcx, leak(format!("fork-{reply}")));
    g.until_drawn("fork-origin");
    let ChatTarget::Thread(root) = g.active() else {
        panic!("expected a new thread")
    };
    assert_eq!(g.targets().len(), 2);
    click(&mut g.vcx, "fork-origin");
    g.until_active(ChatTarget::Primary);
    menu(&mut g.vcx, row(root));
    click(&mut g.vcx, "sidebar-remove");
    click(&mut g.vcx, "sidebar-cancel");
    assert_eq!(g.targets().len(), 2);
    menu(&mut g.vcx, row(root));
    click(&mut g.vcx, "sidebar-remove");
    click(&mut g.vcx, "sidebar-confirm");
    pump_until(&mut g.vcx, "only the source remains", |vcx| {
        bounds(vcx, row(root)).is_none()
    });
    assert_eq!(g.targets(), [ChatTarget::Primary]);
    g.until_said(FIRST);
}

#[test]
fn removing_the_first_thread_keeps_the_renamed_one_selected_in_a_new_window() {
    let mut g = started();
    new_thread(&mut g.vcx);
    g.until_active(ChatTarget::New);
    let root = g.say("Second plan");
    g.until_active(ChatTarget::Thread(root));
    menu(&mut g.vcx, row(root));
    click(&mut g.vcx, "sidebar-rename");
    g.until_drawn("sidebar-name");
    g.vcx.simulate_keystrokes("ctrl-a");
    g.vcx.simulate_input("Water garden");
    click(&mut g.vcx, "sidebar-confirm");
    let project = g.project;
    pump_for(&mut g.vcx, &g.client, ("renamed thread", WAIT), |s| {
        s.projects
            .get(&project)?
            .conversations()
            .iter()
            .any(|c| c.target == ChatTarget::Thread(root) && c.title == "Water garden")
            .then_some(())
    });
    pump_until(&mut g.vcx, "menu dismissed", |vcx| {
        bounds(vcx, "sidebar-menu").is_none()
    });
    menu(&mut g.vcx, PRIMARY);
    click(&mut g.vcx, "sidebar-remove");
    click(&mut g.vcx, "sidebar-confirm");
    pump_until(&mut g.vcx, "primary removed", |vcx| {
        bounds(vcx, PRIMARY).is_none()
    });
    let (window, mut vcx) = g.run.open(g.client.clone());
    pump_until(&mut vcx, "project reopens", |vcx| {
        bounds(vcx, row(root)).is_some()
    });
    assert_eq!(active(window, &vcx, project), ChatTarget::Thread(root));
    assert!(bounds(&mut vcx, PRIMARY).is_none());
}

#[test]
fn middle_drag_pans_the_chat_and_its_scrollbar_can_return_to_live_output() {
    use gpui::{Modifiers, MouseButton, point};
    let mut g = started();
    let note = g.send_from_another_client(
        &"A long line about the beds.\n".repeat(80),
        ChatTarget::Primary,
    );
    g.until_said("A long line");
    g.run.settle(&g.client, g.project);
    let post = leak(format!("post-message:{note}"));
    g.until_drawn(post);
    let vcx = &mut g.vcx;
    let list = bounds(vcx, "thread-list-chat").unwrap();
    let center = list.center();
    let start = bounds(vcx, post).unwrap().top();
    assert!(bounds(vcx, "latest-output").is_none());
    let pressed = MouseButton::Middle;
    let mods = Modifiers::none();
    vcx.simulate_mouse_down(center, pressed, mods);
    let end = center + point(px(0.), px(104.));
    vcx.simulate_mouse_move(end, Some(pressed), mods);
    pump(vcx);
    let moved = bounds(vcx, post).unwrap().top();
    assert!(
        (moved - start - px(104.)).abs() < px(2.),
        "{start:?} to {moved:?}"
    );
    assert!(bounds(vcx, "latest-output").is_some());
    vcx.simulate_mouse_up(end, pressed, mods);
    vcx.simulate_mouse_move(center, None, mods);
    pump(vcx);
    assert_eq!(bounds(vcx, post).unwrap().top(), moved);
    let bottom = point(list.right() - px(6.), list.bottom() - px(6.));
    vcx.simulate_mouse_down(bottom, MouseButton::Left, mods);
    vcx.simulate_mouse_up(bottom, MouseButton::Left, mods);
    pump(vcx);
    assert!(bounds(vcx, "latest-output").is_none());
    vcx.simulate_mouse_down(bottom, MouseButton::Left, mods);
    vcx.simulate_mouse_move(point(bottom.x, list.top()), Some(MouseButton::Left), mods);
    pump(vcx);
    assert!(bounds(vcx, "latest-output").is_some());
    assert!(bounds(vcx, post).unwrap().top() > moved);
    vcx.simulate_mouse_move(bottom, Some(MouseButton::Left), mods);
    vcx.simulate_mouse_up(bottom, MouseButton::Left, mods);
    pump(vcx);
    assert!(bounds(vcx, "latest-output").is_none());
    assert_eq!(bounds(vcx, post).unwrap().top(), start);
}
