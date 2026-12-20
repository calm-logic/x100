use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use x100_core::action::AskMeAbout;
use x100_core::effort::EffortRange;
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, RunId, Ulid};
use x100_core::money::Money;
use x100_core::party::Actor;
use x100_core::project::Settings;
use x100_core::run::Lease;
use x100_core::thread::{ItemBody, NewThreadItem, ThreadKey};
use x100_core::time::{Clock, Timestamp};
use x100_store::ProjectStore;

const BATCH: usize = 4;

struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after 1970")
            .as_millis();
        Timestamp::from_millis(ms as u64)
    }
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("a project directory"));
    let store = ProjectStore::open(&dir, Arc::new(SystemClock)).expect("opens");
    let lead = AgentId::from_u128(1);
    if store.log.last().is_none() {
        let created = ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead,
            settings: Settings {
                effort: EffortRange::FULL,
                ask_me_about: AskMeAbout::Nothing,
                budget: Money::from_dollars(10),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: x100_core::spec::SPEC_DIR.into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                code_mode: false,
                after_merge: None,
                pipeline: Vec::new(),
                reflection: Default::default(),
                allowed: Default::default(),
            },
        };
        store.log.append(Actor::Builder, created).expect("created");
    }
    let lease = Lease::first(RunId::new(Ulid::from_parts(1, 1)));
    let mut out = std::io::stdout().lock();
    let mut i = 0usize;
    loop {
        i += 1;
        let url = format!("http://preview/{i}/{}", "x".repeat(i * 37 % 4000));
        let events = if i.is_multiple_of(3) {
            (0..BATCH)
                .map(|k| {
                    let url = format!("batch/{i}/{k}/{BATCH}/{}", "y".repeat(i * 53 % 3000));
                    (Actor::Daemon, ProjectEvent::PreviewSet { url })
                })
                .collect()
        } else {
            vec![(Actor::Daemon, ProjectEvent::PreviewSet { url })]
        };
        let mut last = 0;
        for e in store.log.append_all(events).expect("appends") {
            writeln!(out, "event {}", e.seq.0).expect("stdout");
            last = e.seq.0;
        }
        out.flush().expect("flush");
        let key = ThreadKey::run(lead, lease.run);
        let entry = NewThreadItem::for_run(
            &key,
            lease,
            lease.run,
            format!("appender:{last}"),
            SystemClock.now(),
            ItemBody::Text {
                text: format!("line {i}"),
            },
        );
        let (_, stored) = store.threads.upsert(entry).expect("appends");
        writeln!(out, "item {}", stored.position.0).expect("stdout");
        out.flush().expect("flush");
    }
}
