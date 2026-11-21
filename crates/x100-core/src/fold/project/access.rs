//! The paths the builder gave the project's agents, and the requests the builder denied (R16).
//! A grant is the builder's alone: by an `@` in a message of theirs that names it, or as an agent's
//! request the builder approved is carried out. The fold refuses any other.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::access::{Access, Found, Given, Grant, covers, mentions, spotted};
use crate::action::{ActionEvent, ActionState, Request};
use crate::fold::records::ActionRecord;
use crate::fold::{Corrupt, Fail};
use crate::id::ActionId;
use crate::message::{Message, Route};
use crate::party::Actor;
use crate::time::Timestamp;
use crate::tool::ToolCall;

/// One grant in force, and when it was made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantRecord {
    pub grant: Grant,
    pub at: Timestamp,
}

/// A request the builder denied. An agent may not ask for the path again until the builder names
/// it in a message, or grants it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Denial {
    pub action: ActionId,
    /// The path as the agent wrote it.
    pub written: String,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct AccessIndex {
    /// By the path each shows.
    grants: BTreeMap<PathBuf, GrantRecord>,
    /// By where the denied request's path led.
    denied: BTreeMap<PathBuf, Denial>,
}

/// What an agent asked for, from its action's record: the path as written, the access, and what
/// the daemon found there.
pub fn requested(record: &ActionRecord) -> Option<(&str, Access, &Found)> {
    match &record.action.request {
        Request::Tool {
            call:
                ToolCall::RequestAccess {
                    path,
                    access,
                    found: Some(found),
                    ..
                },
            ..
        } => Some((path, *access, found)),
        _ => None,
    }
}

impl ProjectState {
    /// Every grant in force, by path.
    pub fn grants(&self) -> impl Iterator<Item = &GrantRecord> {
        self.access.grants.values()
    }

    /// The grant that already gives `path` with at least `access`, if one does.
    pub fn granted(&self, path: &Path, access: Access) -> Option<&GrantRecord> {
        self.grants().find(|g| covers(&g.grant, path, access))
    }

    /// The builder's denial of a request for `path`, while it stands.
    pub fn denial(&self, path: &Path) -> Option<&Denial> {
        self.access.denied.get(path)
    }

    /// The grants an `@` in this message made.
    pub fn granted_by(&self, message: crate::id::MessageId) -> impl Iterator<Item = &GrantRecord> {
        self.grants().filter(
            move |g| matches!(g.grant.given, Given::Mention { message: m, .. } if m == message),
        )
    }

    pub(super) fn access_granted(
        &mut self,
        s: Stamp,
        grant: &Grant,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let builders = match &grant.given {
            // The fold cannot follow links or know the builder's home, so it finds the mention as
            // written; where it leads the daemon looked at.
            Given::Mention { message, written } => {
                s.by == Actor::Builder
                    && self.messages.get(message).is_some_and(|m| {
                        m.message.route == Route::BuilderToCeo
                            && written.as_ref().is_none_or(|w| {
                                mentions(&m.message.body).iter().any(|n| n.written == *w)
                            })
                    })
            }
            Given::Request { action } => self
                .actions
                .get(action)
                .filter(|r| r.state == ActionState::Approved)
                .and_then(requested)
                .is_some_and(|(_, access, found)| {
                    found.path == grant.path && access == grant.access && found.kind == grant.kind
                }),
        };
        if !builders {
            return Err((None, Corrupt::BuildersOnly));
        }
        self.access.denied.remove(&grant.path);
        self.access.grants.insert(
            grant.path.clone(),
            GrantRecord {
                grant: grant.clone(),
                at: s.at,
            },
        );
        ch.part(ProjectPart::Settings);
        Ok(())
    }

    pub(super) fn access_revoked(
        &mut self,
        s: Stamp,
        path: &Path,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if s.by != Actor::Builder {
            return Err((None, Corrupt::BuildersOnly));
        }
        if self.access.grants.remove(path).is_none() {
            return Err((None, Corrupt::Unknown));
        }
        ch.part(ProjectPart::Settings);
        Ok(())
    }

    /// A denied request stands against its path.
    pub(super) fn access_decided(&mut self, s: Stamp, action: ActionId, event: &ActionEvent) {
        if *event != ActionEvent::Denied {
            return;
        }
        if let Some((written, _, found)) = self.actions.get(&action).and_then(requested) {
            let denial = Denial {
                action,
                written: written.to_owned(),
                at: s.at,
            };
            self.access.denied.insert(found.path.clone(), denial);
        }
    }

    /// A message of the builder's that names a denied path again lets an agent ask for it again.
    pub(super) fn access_named(&mut self, m: &Message) {
        if m.route != Route::BuilderToCeo || self.access.denied.is_empty() {
            return;
        }
        let named: Vec<String> = mentions(&m.body)
            .into_iter()
            .map(|n| n.path)
            .chain(spotted(&m.body))
            .collect();
        self.access.denied.retain(|path, d| {
            !named
                .iter()
                .any(|n| *n == d.written || Path::new(n) == path.as_path())
        });
    }
}
