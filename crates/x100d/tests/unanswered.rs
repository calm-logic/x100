mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::ChatItem;
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::settings::DaemonSetting;
use x100_proto::{LogId, LogPage, Page, ReadLog, SendChat, SetDaemonSetting};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_the_lead_leaves_unanswered_brings_a_reminder_then_a_notice_in_the_chat() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "unanswered").await;
    client
        .request(SetDaemonSetting {
            setting: DaemonSetting::TurnsWithoutProgress(2),
        })
        .await
        .unwrap();
    client
        .request(SendChat {
            target: None,
            project,
            body: "SAY NOTHING".into(),
            attachments: vec![],
            in_reply_to: None,
            pick: None,
        })
        .await
        .unwrap();
    let notice = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.chat().iter().find_map(|c| match c.item {
                ChatItem::Message(m) => p
                    .message(m)
                    .filter(|m| m.message.route == Route::DaemonToBuilder)
                    .map(|m| m.message.body.clone()),
                _ => None,
            })
        })
        .await
        .expect("the chat tells the builder");
    assert_eq!(
        notice,
        "The project lead ended its turns without answering \"SAY NOTHING\". Ask again, or see the Log for \
         what it did."
    );
    let page = client
        .request(ReadLog {
            log: LogId::Project(project),
            page: Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        })
        .await
        .unwrap();
    let LogPage::Project { events } = page else {
        panic!("a project's log")
    };
    let reminders: Vec<u32> = events
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::Unanswered { turns, .. },
                        ..
                    },
                ..
            } => Some(*turns),
            _ => None,
        })
        .collect();
    assert_eq!(reminders, [1], "one reminder below a limit of two turns");
    daemon.terminate();
}
