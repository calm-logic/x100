use std::collections::BTreeSet;
use std::time::Duration;

use x100_client::{Client, ClientError, words};
use x100_core::event::Seq;
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::message::Route;

use super::{failed, log_prefix, log_range, project};
use crate::tools::Args;
use crate::view;

pub(super) fn quiet(p: &ProjectState) -> bool {
    use x100_core::run::LeaseState;
    let busy = p.leases().any(|d| {
        matches!(
            d.state,
            LeaseState::Starting | LeaseState::Running | LeaseState::Compacting
        )
    });
    !busy && p.agents().all(|a| !a.inbox.has_waking_item())
}

fn waiting_keys(p: &ProjectState) -> BTreeSet<x100_core::fold::Key> {
    p.waiting().iter().map(|w| w.key()).collect()
}

pub(super) async fn wait(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let secs = a.number("timeout_secs").unwrap_or(60).min(600);
    let until = a.text("until").unwrap_or("event");
    let invocation = c.state();
    let initial = invocation
        .projects
        .get(&id)
        .ok_or("The project is no longer held.")?;
    let target = super::conversation(initial, a, false)?;
    let now = initial.seq();
    let after = a.number("after").map(Seq).or(now);
    if after > now {
        return Err("after is ahead of this project's current log cursor".into());
    }
    let use_snapshot = after == now;
    let mut prior = if use_snapshot {
        Vec::new()
    } else {
        log_prefix(c, id, after).await?
    };
    let before = if use_snapshot {
        initial.clone()
    } else {
        ProjectState::fold(&prior).map_err(|e| e.to_string())?
    };
    let waited_before = waiting_keys(&before);
    let daemon_before = invocation
        .daemon
        .waiting([&before])
        .iter()
        .map(|w| w.key())
        .collect();
    let found = c
        .wait_for(Duration::from_secs(secs), |s| {
            let p = s.projects.get(&id)?;
            let moved = p.seq() > after;
            let done = match until {
                "chat" => p.chat().iter().any(|e| {
                    Some(e.seq) > after
                        && !p.is_held_back(e)
                        && target.is_none_or(|t| t == view::chat_target(p, &e.item))
                        && match e.item {
                            ChatItem::Message(m) => p
                                .message(m)
                                .is_some_and(|m| m.message.route != Route::BuilderToLead),
                            ChatItem::Report { .. } => true,
                        }
                }),
                "inbox" => !waiting_keys(p).is_subset(&waited_before),
                "idle" => moved && quiet(p),
                _ => moved,
            };
            done.then_some(())
        })
        .await;
    let snapshot = c.state();
    let (seq, name, chat, project_lead) = {
        let s = &snapshot;
        let p = s.projects.get(&id);
        (
            p.and_then(|p| p.seq()),
            words::project_name(p),
            p.map(|p| view::chat_lines(p, after, target))
                .unwrap_or_default(),
            p.map(view::lead).unwrap_or_default(),
        )
    };
    let seq_words = seq.map_or_else(|| "0".to_owned(), |s| s.0.to_string());
    let mut out = match found {
        Ok(()) => format!(
            "New in {name} since #{}, now at #{seq_words}:\n",
            after.map_or(0, |s| s.0)
        ),
        Err(ClientError::Timeout) => {
            format!("Nothing new ({until}) in {secs}s in {name}; it is at #{seq_words}.\n")
        }
        Err(e) => return Err(failed(e)),
    };
    {
        if !chat.is_empty() {
            out.push_str(&format!("Chat:\n{}\n", chat.join("\n")));
        }
        let raw = a.flag("raw").unwrap_or(false);
        let delta = log_range(c, id, after, seq).await?;
        let events = if use_snapshot {
            delta
        } else {
            prior.extend(delta);
            prior
        };
        let waiting = view::new_inbox_lines(&snapshot, id, &before, &daemon_before);
        let at_cursor = if use_snapshot {
            snapshot
                .projects
                .get(&id)
                .ok_or("The project is no longer held.")?
                .clone()
        } else {
            ProjectState::fold(&events).map_err(|e| e.to_string())?
        };
        let lines = view::log_lines(&events, &at_cursor, &snapshot.daemon, after, raw, false);
        if raw {
            out.push_str("Raw log:\n");
            for line in &lines {
                out.push_str(line);
                out.push('\n');
            }
        } else {
            out.push_str(&format!(
                "Log: {} changed outcomes; read with `log` after={} (raw=true for audit).\n",
                lines.len(),
                after.map_or(0, |s| s.0)
            ));
        }
        if waiting.is_empty() {
            out.push_str("No new inbox items.\n");
        } else {
            out.push_str(&format!("New inbox items:\n{}\n", waiting.join("\n")));
        }
    }
    out.push_str(&project_lead);
    out.push_str(&format!(
        "\nNext: `wait` project={id} after={seq_words}{}",
        if until == "event" {
            String::new()
        } else {
            format!(" until={until}")
        }
    ));
    if let Some(filter) = a.text("conversation") {
        out.push_str(&format!(" conversation={}", filter.trim()));
    }
    Ok(out)
}
