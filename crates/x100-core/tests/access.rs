//! The paths the builder gives the project's agents (R16), as the fold holds them: only the
//! builder grants, by an `@` in a message of theirs or by an approved request; a denied request
//! stands until the builder names the path again; only the builder takes a grant back.

use std::path::{Path, PathBuf};

use x100_core::access::{Access, Found, Given, Grant, PathKind};
use x100_core::action::{
    Action, ActionEvent, ActionKind, AskMeAbout, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::id::{ActionId, AgentId, DriverId, MessageId};
use x100_core::message::{Message, Route};
use x100_core::money::{Money, Percent};
use x100_core::party::Actor;
use x100_core::project::Settings;
use x100_core::time::Timestamp;
use x100_core::tool::ToolCall;

const CEO: AgentId = AgentId::from_u128(1);
const PHOTOS: &str = "/srv/photos";

struct Log {
    state: ProjectState,
    seq: u64,
}

impl Log {
    fn new() -> Log {
        let mut log = Log {
            state: ProjectState::default(),
            seq: 0,
        };
        let created = ProjectEvent::Created {
            ceo: CEO,
            charter: "Own the outcome.".into(),
            effort: EffortRange::FULL,
            settings: Settings {
                ask_me_about: AskMeAbout::Nothing,
                budget: Money::from_dollars(50),
                lab_share: Percent::new(10).unwrap(),
                review: Default::default(),
                sandbox: Default::default(),
                trial_before_commit: false,
                remote_repo: false,
                reflection: Default::default(),
                allowed: Default::default(),
            },
        };
        log.push(Actor::Builder, created).unwrap();
        log
    }

    fn push(&mut self, by: Actor, event: ProjectEvent) -> Result<(), Corrupt> {
        self.seq += 1;
        let envelope = Envelope {
            seq: Seq(self.seq),
            at: Timestamp::from_millis(1_000 + self.seq),
            by,
            event,
        };
        self.state.apply(&envelope).map(drop).map_err(|e| {
            self.seq -= 1;
            e.cause
        })
    }

    fn message(&mut self, n: u128, route: Route, body: &str) -> MessageId {
        let id = MessageId::from_u128(n);
        let by = match route {
            Route::BuilderToCeo => Actor::Builder,
            _ => Actor::Agent(CEO),
        };
        let message = Message {
            id,
            route,
            body: body.into(),
            attachments: Vec::new(),
            in_reply_to: None,
            model: None,
            effort: None,
        };
        self.push(by, ProjectEvent::MessageSent(message)).unwrap();
        id
    }

    /// An agent's request for the photos, held for the builder.
    fn request(&mut self, n: u128) -> ActionId {
        let id = ActionId::from_u128(n);
        let call = ToolCall::RequestAccess {
            path: PHOTOS.into(),
            access: Access::ReadWrite,
            reason: "The builder wants them resized.".into(),
            found: Some(Found {
                path: PHOTOS.into(),
                kind: PathKind::Folder,
                bytes: 2048,
                files: 2,
                counted_all: true,
                repository: false,
            }),
        };
        let action = Action {
            id,
            agent: CEO,
            request: Request::Tool {
                driver: DriverId::from_u128(9),
                call,
            },
        };
        self.push(Actor::Agent(CEO), ProjectEvent::ActionProposed(action))
            .unwrap();
        let classified = ActionEvent::Classified(Classification {
            kind: ActionKind::PathAccess,
            risk: Risk::High,
            by: ClassifiedBy::Rules,
            why: "Only the builder gives agents a path.".into(),
        });
        for event in [classified, ActionEvent::Held] {
            self.push(Actor::Daemon, ProjectEvent::Action { action: id, event })
                .unwrap();
        }
        id
    }

    fn decide(&mut self, action: ActionId, event: ActionEvent) {
        self.push(Actor::Builder, ProjectEvent::Action { action, event })
            .unwrap();
    }
}

fn grant(path: &str, given: Given) -> ProjectEvent {
    ProjectEvent::AccessGranted(Grant {
        path: path.into(),
        kind: PathKind::Folder,
        access: Access::ReadWrite,
        given,
    })
}

fn by_mention(message: MessageId, written: &str) -> ProjectEvent {
    let written = Some(written.to_owned());
    grant(PHOTOS, Given::Mention { message, written })
}

#[test]
fn an_at_in_a_message_of_the_builders_grants_and_nothing_else_does() {
    let mut log = Log::new();
    let theirs = log.message(1, Route::BuilderToCeo, "resize @/srv/photos");
    let chiefs = log.message(2, Route::CeoToBuilder, "may I see @/srv/photos?");
    let by_mention = |message| by_mention(message, "@/srv/photos");
    assert_eq!(
        log.push(Actor::Agent(CEO), by_mention(theirs)),
        Err(Corrupt::BuildersOnly),
        "an agent cannot write the builder's grant"
    );
    assert_eq!(
        log.push(Actor::Builder, by_mention(chiefs)),
        Err(Corrupt::BuildersOnly),
        "a grant names a message of the builder's"
    );
    assert!(log.state.grants().next().is_none());
    log.push(Actor::Builder, by_mention(theirs)).unwrap();
    let granted = log
        .state
        .granted(Path::new("/srv/photos/a.png"), Access::ReadWrite)
        .expect("what is inside the folder is granted");
    assert_eq!(granted.grant.path, PathBuf::from(PHOTOS));
    assert_eq!(log.state.granted_by(theirs).count(), 1);
}

#[test]
fn a_grant_by_at_names_a_mention_its_message_makes() {
    let mut log = Log::new();
    let theirs = log.message(1, Route::BuilderToCeo, "resize the photos at @/srv/other");
    for written in ["@/srv/photos", "/srv/other", "@/srv/oth"] {
        assert_eq!(
            log.push(Actor::Builder, by_mention(theirs, written)),
            Err(Corrupt::BuildersOnly),
            "{written} is no mention the message makes"
        );
    }
    let quoted = log.message(2, Route::BuilderToCeo, "resize @\"/srv/photos\"");
    log.push(Actor::Builder, by_mention(quoted, "@\"/srv/photos\""))
        .unwrap();
    // A grant stored before the mention was recorded was taken without that check.
    let before = grant(
        PHOTOS,
        Given::Mention {
            message: theirs,
            written: None,
        },
    );
    log.push(Actor::Builder, before).unwrap();
}

#[test]
fn a_request_grants_only_once_the_builder_approves_it_and_as_it_was_asked() {
    let mut log = Log::new();
    let held = log.request(10);
    let by_request = grant(PHOTOS, Given::Request { action: held });
    assert_eq!(
        log.push(Actor::Agent(CEO), by_request.clone()),
        Err(Corrupt::BuildersOnly),
        "a held request grants nothing"
    );
    log.decide(held, ActionEvent::Approved);
    assert_eq!(
        log.push(
            Actor::Agent(CEO),
            grant("/srv", Given::Request { action: held })
        ),
        Err(Corrupt::BuildersOnly),
        "an approval grants the path the builder saw, not another"
    );
    log.push(Actor::Agent(CEO), by_request).unwrap();
    assert!(
        log.state
            .granted(Path::new(PHOTOS), Access::ReadWrite)
            .is_some()
    );
}

#[test]
fn a_denial_stands_until_the_builder_names_the_path_again() {
    let mut log = Log::new();
    let denied = log.request(10);
    log.decide(denied, ActionEvent::Denied);
    assert_eq!(
        log.state.denial(Path::new(PHOTOS)).map(|d| d.action),
        Some(denied)
    );
    log.message(1, Route::BuilderToCeo, "never mind the photos");
    assert!(log.state.denial(Path::new(PHOTOS)).is_some());
    log.message(2, Route::BuilderToCeo, "fine, resize /srv/photos after all");
    assert!(log.state.denial(Path::new(PHOTOS)).is_none());
}

#[test]
fn only_the_builder_takes_a_grant_back() {
    let mut log = Log::new();
    let theirs = log.message(1, Route::BuilderToCeo, "resize @/srv/photos");
    log.push(Actor::Builder, by_mention(theirs, "@/srv/photos"))
        .unwrap();
    let revoke = ProjectEvent::AccessRevoked {
        path: PHOTOS.into(),
    };
    assert_eq!(
        log.push(Actor::Agent(CEO), revoke.clone()),
        Err(Corrupt::BuildersOnly)
    );
    log.push(Actor::Builder, revoke.clone()).unwrap();
    assert!(log.state.grants().next().is_none());
    assert_eq!(
        log.push(Actor::Builder, revoke),
        Err(Corrupt::Unknown),
        "what is not granted cannot be taken back"
    );
}

/// Each capability the check may be granted beyond an agent's sandbox is the builder's to give:
/// a setting change that grants one, from any agent and whatever tool it came through, is
/// refused where every event is folded, and the builder's is taken.
#[test]
fn only_the_builder_grants_the_check_what_an_agents_sandbox_lacks() {
    use std::time::Duration;
    use x100_core::project::SettingChange;
    use x100_core::review::{CheckCommand, CheckGates};
    let base = CheckCommand {
        command: "cargo test --workspace -- --show-output".into(),
        dir: "".into(),
        limit: Duration::from_secs(1800),
        network: false,
        nested_sandbox: false,
        browser: None,
        session_bus: false,
        gates: CheckGates::Main,
    };
    let grants = [
        CheckCommand {
            network: true,
            ..base.clone()
        },
        CheckCommand {
            nested_sandbox: true,
            ..base.clone()
        },
        CheckCommand {
            browser: Some("/opt/google/chrome/chrome".into()),
            ..base.clone()
        },
        CheckCommand {
            session_bus: true,
            ..base.clone()
        },
    ];
    let mut log = Log::new();
    for granted in grants {
        let change = || ProjectEvent::SettingChanged(SettingChange::Check(Some(granted.clone())));
        assert_eq!(
            log.push(Actor::Agent(CEO), change()),
            Err(Corrupt::BuildersOnly),
            "an agent granted the check {:?}",
            granted.granted()
        );
        assert_ne!(
            log.state.project().unwrap().settings.review.check.as_ref(),
            Some(&granted)
        );
        log.push(Actor::Builder, change()).unwrap();
        assert_eq!(
            log.state.project().unwrap().settings.review.check.as_ref(),
            Some(&granted)
        );
    }
    // Taking a grant back is the builder's too.
    assert_eq!(
        log.push(
            Actor::Agent(CEO),
            ProjectEvent::SettingChanged(SettingChange::Check(Some(base)))
        ),
        Err(Corrupt::BuildersOnly)
    );
}
