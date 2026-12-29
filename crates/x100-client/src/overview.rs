use x100_core::fold::{ChatItem, DaemonState, ProjectState};
use x100_core::id::MessageId;
use x100_core::message::{ChatTarget, Route};
use x100_core::task_search::TaskStatus;
use x100_proto::{ChatOverview, LastSaid, OfferedModel, TaskList, TaskRow};

use crate::models::ModelCatalog;
use crate::roadmap::{Folding, Roadmap, Row, Status};
use crate::words::capital;

const MAX_CHARS: usize = 300;

pub fn tasks(project: &ProjectState) -> TaskList {
    let map = Roadmap::read(project, &Folding::everything());
    let tasks = map
        .rows
        .iter()
        .filter_map(|row| task(project, row))
        .collect();
    TaskList { tasks }
}

fn task(project: &ProjectState, row: &Row) -> Option<TaskRow> {
    let record = project.task(row.id)?;
    let assignee = record.state.assignment().map(|given| given.assignee);
    Some(TaskRow {
        task: row.id,
        number: row.number,
        title: clip(&row.title),
        level: row.level,
        parent: record.task.parent,
        status: TaskStatus::of(project, record),
        state: state(row.status),
        live: row.live,
        priority: row.priority,
        conversation: record.task.conversation,
        assignee,
        assignee_name: assignee.map(|agent| project.name_of(agent)),
        opened: record.opened,
        done: record.done_at,
        note: record.progress.as_ref().map(|told| clip(&told.note)),
        needs_you: row.needs_you,
        comments: row.comments,
    })
}

fn state(status: Status) -> String {
    let label = status.label();
    capital(label.rsplit(" \u{b7} ").next().unwrap_or(label))
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_CHARS).collect()
}

pub fn last_said(project: &ProjectState) -> Option<LastSaid> {
    let entry = project
        .chat()
        .iter()
        .rev()
        .find(|entry| !project.is_held_back(entry))?;
    let (by_builder, text) = match &entry.item {
        ChatItem::Message(id) => {
            let message = &project.message(*id)?.message;
            (message.route == Route::BuilderToLead, &message.body)
        }
        ChatItem::Report { report, .. } => (false, &report.summary),
    };
    Some(LastSaid {
        at: entry.at,
        by_builder,
        text: clip(text),
    })
}

pub fn chat(project: &ProjectState, daemon: &DaemonState) -> Option<ChatOverview> {
    let held = project.project()?;
    let run = project.latest_run(held.lead).map(|record| record.run.id);
    let phase = project
        .run_rows()
        .into_iter()
        .find(|row| Some(row.run.id) == run)
        .map(|row| row.phase);
    let catalog = ModelCatalog::read(daemon, Some(project));
    let models = catalog
        .models
        .into_iter()
        .map(|offer| OfferedModel {
            provider: offer.provider.key(),
            provider_label: offer.provider.label().to_owned(),
            model: offer.model,
            label: offer.label,
            short_label: offer.short_label,
            efforts: offer.efforts,
        })
        .collect();
    Some(ChatOverview {
        lead: held.lead,
        run,
        phase,
        pick: held.chat_pick.clone(),
        models,
        efforts: catalog.all_efforts,
        conversations: project.conversations(),
        messages: elsewhere(project),
        turns: project.lead_threads().collect(),
        narration: project.narration_changes().collect(),
        held_back: project
            .chat()
            .iter()
            .filter(|entry| project.is_held_back(entry))
            .map(|entry| entry.seq)
            .collect(),
    })
}

fn elsewhere(project: &ProjectState) -> Vec<(MessageId, MessageId)> {
    project
        .chat()
        .iter()
        .filter_map(|entry| match entry.item {
            ChatItem::Message(id) => match project.message_target(id) {
                ChatTarget::Thread(root) => Some((id, root)),
                _ => None,
            },
            ChatItem::Report { .. } => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use x100_core::id::TaskId;

    use super::*;

    fn fernleaf() -> ProjectState {
        ProjectState::fold(&x100_core::testing::fernleaf().log).unwrap()
    }

    #[test]
    fn each_task_comes_after_the_task_it_is_part_of() {
        let project = fernleaf();
        let list = tasks(&project).tasks;
        assert!(list.len() > 3, "{list:#?}");
        let place: HashMap<TaskId, usize> =
            list.iter().enumerate().map(|(i, t)| (t.task, i)).collect();
        let mut nested = 0;
        for (i, row) in list.iter().enumerate() {
            if let Some(above) = row.parent.and_then(|parent| place.get(&parent)) {
                nested += 1;
                assert!(*above < i, "{row:?}");
            }
        }
        assert!(nested > 0, "{list:#?}");
    }

    #[test]
    fn a_task_names_its_agent_and_says_its_state_in_one_phrase() {
        let project = fernleaf();
        let list = tasks(&project).tasks;
        for row in &list {
            assert!(!row.state.contains('\u{b7}'), "{row:?}");
            assert_eq!(row.assignee.is_some(), row.assignee_name.is_some());
        }
        assert!(list.iter().any(|row| row.assignee_name.is_some()));
    }

    #[test]
    fn a_long_title_is_cut_between_characters() {
        assert_eq!(clip(&"\u{e9}".repeat(400)), "\u{e9}".repeat(MAX_CHARS));
    }

    #[test]
    fn the_chat_names_the_leads_latest_run() {
        let project = fernleaf();
        let lead = project.project().unwrap().lead;
        let chat = chat(&project, &DaemonState::default()).unwrap();
        assert_eq!(chat.lead, lead);
        assert_eq!(chat.run, project.latest_run(lead).map(|r| r.run.id));
        assert_eq!(chat.phase.is_some(), chat.run.is_some());
        assert_eq!(chat.conversations, project.conversations());
    }

    #[test]
    fn a_project_shows_what_was_said_last_in_its_chat() {
        let project = fernleaf();
        let said = last_said(&project).unwrap();
        assert_eq!(said.at, project.chat().last().unwrap().at);
        assert!(!said.text.is_empty());
        assert_eq!(last_said(&ProjectState::default()), None);
    }

    #[test]
    fn a_project_with_no_record_has_no_chat() {
        assert_eq!(
            chat(&ProjectState::default(), &DaemonState::default()),
            None
        );
    }
}
