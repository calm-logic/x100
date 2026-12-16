mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle, px, size};
use x100_app::chat::Composer;
use x100_app::shell::Shell;
use x100_app::tabs::{Open, Tab};
use x100_client::Client;
use x100_core::action::AskMeAbout;
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::{ChatTarget, Route};
use x100_core::project::SettingChange;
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

fn row(first: MessageId) -> &'static str {
    leak(format!("conversation-Garden-{first}"))
}

#[test]
fn the_first_message_starts_the_first_conversation_and_plus_starts_another_in_the_same_project() {
    let mut g = unstarted();
    for absent in [PLUS, PRIMARY, DRAFT] {
        assert!(bounds(&mut g.vcx, absent).is_none(), "{absent} is drawn");
    }
    g.say(FIRST);
    g.until_drawn(PRIMARY);
    assert_eq!(g.active(), ChatTarget::Primary);
    assert_eq!(g.targets(), [ChatTarget::Primary]);
    g.until_said(FIRST);
    icon_with_tip(&mut g.vcx, PLUS, "New conversation");

    let main = |g: &Garden| {
        g.vcx.read(|cx| {
            let shell = g.window.read(cx).unwrap();
            shell.project(g.project).unwrap().main.clone()
        })
    };
    let before = main(&g);
    before.update(&mut g.vcx, |m, cx| m.follow(Open::Tab(Tab::Budget), cx));

    click(&mut g.vcx, PLUS);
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

    click(&mut g.vcx, PLUS);
    assert_eq!(g.draft(), (String::new(), vec![]));
    assert_eq!(picked(&g), model);
    g.type_text("About the pond");

    click(&mut g.vcx, PRIMARY);
    assert_eq!(g.draft(), kept);
    click(&mut g.vcx, PLUS);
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
    click(&mut g.vcx, PLUS);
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

    click(&mut g.vcx, PLUS);
    assert_eq!(g.active(), ChatTarget::New);
    assert_eq!(g.draft(), (String::new(), vec![]));
}

#[test]
fn a_first_message_stored_after_the_builder_left_does_not_pull_them_back() {
    let mut g = started();
    g.type_text("Still on the beds");
    click(&mut g.vcx, PLUS);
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
    click(&mut g.vcx, PLUS);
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
    click(&mut g.vcx, PLUS);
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
