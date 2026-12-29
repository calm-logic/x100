use std::path::{Path, PathBuf};

use x100_core::access::{Access, Found, Given, Grant, PathKind};
use x100_core::action::{
    Action, ActionEvent, ActionKind, AskMeAbout, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::id::{ActionId, AgentId, MessageId, RunId};
use x100_core::message::{Message, Route};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::Settings;
use x100_core::run::Lease;
use x100_core::time::Timestamp;
use x100_core::tool::ToolCall;

const LEAD: AgentId = AgentId::from_u128(1);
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
            name: "Fernleaf".into(),
            lead: LEAD,
            settings: Settings {
                ask_me_about: AskMeAbout::Nothing,
                budget: Money::from_dollars(50),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                code_mode: false,
                after_merge: None,
                pipeline: Vec::new(),
                reflection: Default::default(),
                allowed: Default::default(),
                effort: x100_core::effort::EffortRange::FULL,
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
            *e.cause
        })
    }

    fn message(&mut self, n: u128, route: Route, body: &str) -> MessageId {
        let id = MessageId::from_u128(n);
        let by = match route {
            Route::BuilderToLead => Actor::Builder,
            _ => Actor::Agent(LEAD),
        };
        let message = Message {
            id,
            route,
            body: body.into(),
            attachments: Vec::new(),
            in_reply_to: None,
            question: None,
            thread: None,
            written: None,
            outside: None,
        };
        self.push(by, ProjectEvent::MessageSent(message)).unwrap();
        id
    }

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
            agent: LEAD,
            request: Request::Tool {
                lease: Lease::first(RunId::from_u128(9)),
                call,
            },
        };
        self.push(Actor::Agent(LEAD), ProjectEvent::ActionProposed(action))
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
    let theirs = log.message(1, Route::BuilderToLead, "resize @/srv/photos");
    let leads = log.message(2, Route::LeadToBuilder, "may I see @/srv/photos?");
    let by_mention = |message| by_mention(message, "@/srv/photos");
    assert_eq!(
        log.push(Actor::Agent(LEAD), by_mention(theirs)),
        Err(Corrupt::BuildersOnly),
        "an agent cannot write the builder's grant"
    );
    assert_eq!(
        log.push(Actor::Builder, by_mention(leads)),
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
    let theirs = log.message(1, Route::BuilderToLead, "resize the photos at @/srv/other");
    for written in ["@/srv/photos", "/srv/other", "@/srv/oth"] {
        assert_eq!(
            log.push(Actor::Builder, by_mention(theirs, written)),
            Err(Corrupt::BuildersOnly),
            "{written} is no mention the message makes"
        );
    }
    let quoted = log.message(2, Route::BuilderToLead, "resize @\"/srv/photos\"");
    log.push(Actor::Builder, by_mention(quoted, "@\"/srv/photos\""))
        .unwrap();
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
        log.push(Actor::Agent(LEAD), by_request.clone()),
        Err(Corrupt::BuildersOnly),
        "a held request grants nothing"
    );
    log.decide(held, ActionEvent::Approved);
    assert_eq!(
        log.push(
            Actor::Agent(LEAD),
            grant("/srv", Given::Request { action: held })
        ),
        Err(Corrupt::BuildersOnly),
        "an approval grants the path the builder saw, not another"
    );
    log.push(Actor::Agent(LEAD), by_request).unwrap();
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
    log.message(1, Route::BuilderToLead, "never mind the photos");
    assert!(log.state.denial(Path::new(PHOTOS)).is_some());
    log.message(
        2,
        Route::BuilderToLead,
        "fine, resize /srv/photos after all",
    );
    assert!(log.state.denial(Path::new(PHOTOS)).is_none());
}

#[test]
fn only_the_builder_takes_a_grant_back() {
    let mut log = Log::new();
    let theirs = log.message(1, Route::BuilderToLead, "resize @/srv/photos");
    log.push(Actor::Builder, by_mention(theirs, "@/srv/photos"))
        .unwrap();
    let revoke = ProjectEvent::AccessRevoked {
        path: PHOTOS.into(),
    };
    assert_eq!(
        log.push(Actor::Agent(LEAD), revoke.clone()),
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

#[test]
fn the_release_pipeline_is_the_builders_and_reads_after_merge_first() {
    use x100_core::pipeline::{Stage, StageEnvironment};
    use x100_core::project::SettingChange;

    let mut log = Log::new();
    let none = log.state.project().unwrap().settings.stages();
    assert!(none.is_empty(), "a project with no pipeline has no stages");
    let ship = Stage {
        name: "ship".into(),
        command: "make ship --token example".into(),
        environment: StageEnvironment::Production,
        needs_yes: true,
    };
    let set = ProjectEvent::SettingChanged(SettingChange::Pipeline(vec![ship.clone()]));
    assert_eq!(
        log.push(Actor::Agent(LEAD), set.clone()),
        Err(Corrupt::BuildersOnly),
        "an agent cannot set the pipeline"
    );
    log.push(Actor::Builder, set).unwrap();
    let settings = log.state.project().unwrap().settings.clone();
    assert_eq!(settings.stages(), vec![ship.clone()]);
    let after = x100_core::after_merge::AfterMerge::new("make install");
    log.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::AfterMerge(Some(after.clone()))),
    )
    .unwrap();
    let stages = log.state.project().unwrap().settings.stages();
    assert_eq!(
        stages.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["after-merge", "ship"]
    );
    assert_eq!(stages[0].command, "make install");
    assert!(!stages[0].needs_yes);
    assert_eq!(stages[1], ship);
    log.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::Pipeline(Vec::new())),
    )
    .unwrap();
    let only = log.state.project().unwrap().settings.stages();
    assert_eq!(only, vec![Stage::after_merge(&after)]);
}
