use std::time::Duration;

use x100_core::fold::{DaemonPart, DaemonState};
use x100_core::harness::HarnessKind;
use x100_core::job::JobState;
use x100_core::settings::DaemonSettings;
use x100_core::testing::{CLAUDE, CODEX, FERNLEAF, daemon_log, gpt, sonnet};
use x100_core::time::Timestamp;

fn state() -> DaemonState {
    DaemonState::fold(&daemon_log(Timestamp::from_millis(0))).unwrap()
}

#[test]
fn machines_and_harnesses_with_their_models_and_cool_offs() {
    let s = state();
    let machines: Vec<_> = s.machines().collect();
    assert_eq!(machines.len(), 1);
    assert_eq!((machines[0].name.as_str(), machines[0].cap), ("laptop", 6));

    assert_eq!(s.harness(CLAUDE).unwrap().kind, HarnessKind::ClaudeCode);
    assert_eq!(s.harness(CLAUDE).unwrap().models.len(), 2);
    let codex = s.harness(CODEX).unwrap();
    assert_eq!(codex.models[0].cache_lifetime, Duration::from_secs(3_600));

    assert!(s.cooling_off(&gpt()).is_none());
    let sonnet_cool_off = s.cooling_off(&sonnet()).unwrap();
    assert_eq!(
        sonnet_cool_off.cool_off.until,
        Timestamp::from_millis(3_600_000)
    );
    assert_eq!(s.cool_offs().len(), 1);
}

#[test]
fn credentials_by_reference_projects_settings_and_jobs() {
    let s = state();
    let credentials: Vec<_> = s.credentials().collect();
    assert_eq!(credentials.len(), 1);
    let cloudflare = credentials[0];
    assert_eq!(cloudflare.credential.name, "Cloudflare token");
    assert!(
        cloudflare
            .credential
            .scope
            .hosts
            .contains("api.cloudflare.com")
    );
    assert!(cloudflare.credential.scope.commands.contains("wrangler"));

    let projects: Vec<_> = s.projects().collect();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].0, FERNLEAF);

    assert_eq!(
        *s.settings(),
        DaemonSettings {
            stall_timeout: Duration::from_secs(600),
            ..DaemonSettings::default()
        }
    );

    let states: Vec<_> = s.jobs().map(|j| (j.state.name(), j.fired)).collect();
    assert_eq!(states, vec![("Done", 1), ("Scheduled", 0)]);
    assert!(matches!(
        s.jobs().nth(1).unwrap().state,
        JobState::Scheduled { .. }
    ));
}

#[test]
fn each_daemon_event_says_what_it_changed() {
    let mut s = DaemonState::default();
    for e in daemon_log(Timestamp::from_millis(0)) {
        let changes = s.apply(&e).unwrap();
        assert_eq!(changes.parts.len(), 1, "{:?}", e.event);
        if matches!(e.event, x100_core::event::DaemonEvent::SettingChanged(_)) {
            assert!(changes.parts.contains(&DaemonPart::Settings));
        }
    }
}

#[test]
fn a_rescan_replaces_the_machines_harness_list_and_what_it_passed_over() {
    use x100_core::event::{DaemonEvent, Envelope, Seq};
    use x100_core::harness::PassedOver;
    use x100_core::id::{HarnessId, MachineId};
    use x100_core::party::Actor;

    let mut s = state();
    let machine = s.machines().next().unwrap().id;
    let next = |s: &DaemonState, event| Envelope {
        seq: Seq(s.seq().unwrap().0 + 1),
        at: Timestamp::from_millis(9_000_000),
        by: Actor::Daemon,
        event,
    };
    let passed_over = vec![PassedOver {
        kind: HarnessKind::CodexTerminal,
        why: "no login at /home/b/.codex".into(),
    }];
    let rescan = DaemonEvent::MachineHarnessesSet {
        machine,
        harnesses: vec![CLAUDE],
        passed_over: passed_over.clone(),
    };
    let changes = s.apply(&next(&s, rescan)).unwrap();
    assert!(changes.parts.contains(&DaemonPart::Machines));
    let m = s.machines().next().unwrap();
    assert_eq!(m.harnesses, vec![CLAUDE]);
    assert_eq!(m.passed_over, passed_over);

    let unknown = DaemonEvent::MachineHarnessesSet {
        machine,
        harnesses: vec![HarnessId::from_u128(999)],
        passed_over: Vec::new(),
    };
    assert!(s.apply(&next(&s, unknown)).is_err());
    let no_machine = DaemonEvent::MachineHarnessesSet {
        machine: MachineId::from_u128(999),
        harnesses: vec![CLAUDE],
        passed_over: Vec::new(),
    };
    assert!(s.apply(&next(&s, no_machine)).is_err());
}

mod machines {
    use x100_core::action::Risk;
    use x100_core::event::{DaemonEvent as D, Envelope, Seq};
    use x100_core::fold::{Corrupt, DaemonState};
    use x100_core::harness::Machine;
    use x100_core::id::MachineId;
    use x100_core::machine::{HostKey, MachineHealth, Reach};
    use x100_core::party::Actor;
    use x100_core::time::Timestamp;

    use super::{CLAUDE, state};

    const MAC: MachineId = MachineId::from_u128(70);

    fn key(sha256: &str) -> HostKey {
        HostKey {
            algorithm: "ssh-ed25519".into(),
            sha256: sha256.into(),
        }
    }

    fn mac(id: MachineId, name: &str, host: &str) -> Machine {
        Machine {
            id,
            name: name.into(),
            harnesses: Vec::new(),
            cap: 0,
            passed_over: Vec::new(),
            reach: Reach::Ssh {
                host: host.parse().unwrap(),
                user: None,
                port: None,
                host_key: key("one"),
            },
            risk_floor: Risk::Low,
            health: None,
        }
    }

    fn apply(s: &mut DaemonState, by: Actor, event: D) -> Result<(), Corrupt> {
        let e = Envelope {
            seq: Seq(s.seq().unwrap().0 + 1),
            at: Timestamp::from_millis(9_000_000),
            by,
            event,
        };
        s.apply(&e).map(|_| ()).map_err(|e| *e.cause)
    }

    fn with_mac() -> DaemonState {
        let mut s = state();
        let added = D::MachineAdded(mac(MAC, "mac", "mac.local"));
        apply(&mut s, Actor::Builder, added).unwrap();
        s
    }

    #[test]
    fn a_machine_joins_only_once_by_name_and_by_address() {
        let mut s = with_mac();
        let mut add = |m: Machine| apply(&mut s, Actor::Builder, D::MachineAdded(m));
        let other = MachineId::from_u128(71);
        assert_eq!(
            add(mac(other, "MAC", "elsewhere")),
            Err(Corrupt::MachineNameTaken("mac".into()))
        );
        assert_eq!(
            add(mac(other, "second", "MAC.local")),
            Err(Corrupt::MachineAddressTaken("mac".into()))
        );
        assert_eq!(
            add(mac(other, "two words", "elsewhere")),
            Err(Corrupt::MachineName("two words".into()))
        );
        let second_here = Machine {
            reach: Reach::Here,
            ..mac(other, "also-here", "x")
        };
        assert_eq!(
            add(second_here),
            Err(Corrupt::MachineAddressTaken("laptop".into()))
        );
        assert_eq!(add(mac(other, "second", "elsewhere")), Ok(()));
        assert_eq!(s.here().unwrap().name, "laptop");
        assert_eq!(s.machine_named("Second").unwrap().id, other);
    }

    #[test]
    fn only_the_builder_adds_confirms_rates_and_removes_a_remote_machine() {
        let mut s = with_mac();
        let confirmed = D::MachineHostKeyConfirmed {
            machine: MAC,
            host_key: key("two"),
        };
        let floor = D::MachineRiskFloorSet {
            machine: MAC,
            floor: Risk::High,
        };
        let gone = D::MachineRemoved { machine: MAC };
        let second = D::MachineAdded(mac(MachineId::from_u128(71), "second", "elsewhere"));
        for event in [&confirmed, &floor, &gone, &second] {
            assert_eq!(
                apply(&mut s, Actor::Daemon, event.clone()),
                Err(Corrupt::BuildersOnly)
            );
        }
        apply(&mut s, Actor::Builder, confirmed).unwrap();
        apply(&mut s, Actor::Builder, floor).unwrap();
        let m = s.machine(MAC).unwrap();
        assert!(matches!(&m.reach, Reach::Ssh { host_key, .. } if *host_key == key("two")));
        assert_eq!(m.risk_floor, Risk::High);
        apply(&mut s, Actor::Builder, gone).unwrap();
        assert!(s.machine(MAC).is_none());
    }

    #[test]
    fn health_is_recorded_only_when_it_differs_and_a_new_key_clears_it() {
        let mut s = with_mac();
        let changed = D::MachineSeen {
            machine: MAC,
            health: MachineHealth::HostKeyChanged,
        };
        apply(&mut s, Actor::Daemon, changed.clone()).unwrap();
        assert_eq!(
            apply(&mut s, Actor::Daemon, changed),
            Err(Corrupt::NoChange)
        );
        let confirmed = D::MachineHostKeyConfirmed {
            machine: MAC,
            host_key: key("two"),
        };
        apply(&mut s, Actor::Builder, confirmed).unwrap();
        assert_eq!(s.machine(MAC).unwrap().health, None);
    }

    #[test]
    fn a_remote_machine_never_offers_a_harness_and_the_one_here_is_never_removed() {
        let mut s = with_mac();
        let here = s.here().unwrap().id;
        let harnesses = D::MachineHarnessesSet {
            machine: MAC,
            harnesses: vec![CLAUDE],
            passed_over: Vec::new(),
        };
        let cap = D::MachineCapSet {
            machine: MAC,
            cap: 4,
        };
        for event in [harnesses, cap] {
            assert_eq!(
                apply(&mut s, Actor::Daemon, event),
                Err(Corrupt::MachineIsRemote)
            );
        }
        let carrying = Machine {
            harnesses: vec![CLAUDE],
            ..mac(MachineId::from_u128(71), "second", "elsewhere")
        };
        assert_eq!(
            apply(&mut s, Actor::Builder, D::MachineAdded(carrying)),
            Err(Corrupt::MachineIsRemote)
        );
        let gone = D::MachineRemoved { machine: here };
        assert_eq!(
            apply(&mut s, Actor::Builder, gone),
            Err(Corrupt::MachineIsHere)
        );
    }
}

mod phones {
    use x100_core::bytes::Bytes;
    use x100_core::event::{DaemonEvent as D, Envelope, Revocation, Seq};
    use x100_core::fold::Corrupt;
    use x100_core::id::{DeviceId, Ulid};
    use x100_core::party::Actor;

    use super::*;

    fn apply(s: &mut DaemonState, at: u64, event: D) -> Result<(), Corrupt> {
        let e = Envelope {
            seq: Seq(s.seq().unwrap().0 + 1),
            at: Timestamp::from_millis(at),
            by: Actor::Builder,
            event,
        };
        s.apply(&e).map(|_| ()).map_err(|e| *e.cause)
    }

    fn made(at: u64) -> DeviceId {
        DeviceId::new(Ulid::from_parts(at, 1))
    }

    fn paired(device: DeviceId, key: u8) -> D {
        D::DevicePaired {
            device,
            name: "Pixel".into(),
            key: Bytes(vec![key]),
            from: None,
        }
    }

    fn learned(device: DeviceId, key: u8, at: u64) -> D {
        D::DeviceRevoked {
            device,
            learned: Some(Revocation {
                key: Bytes(vec![key]),
                at: Timestamp::from_millis(at),
            }),
        }
    }

    #[test]
    fn a_revocation_learned_from_elsewhere_goes_by_the_key_and_the_time() {
        let (ours, theirs) = (made(10_000_000), made(10_000_001));
        for (at, left) in [(10_000_500, 0), (9_999_999, 1)] {
            let mut s = state();
            apply(&mut s, 10_000_000, paired(ours, 1)).unwrap();
            apply(&mut s, 10_001_000, learned(theirs, 1, at)).unwrap();
            assert_eq!(s.devices().count(), left, "{at}");
            assert!(s.is_revoked(theirs, &Bytes(vec![1])));
        }
    }

    #[test]
    fn a_revoked_key_is_taken_again_only_under_an_id_made_later() {
        let mut s = state();
        let first = made(10_000_000);
        apply(&mut s, 10_000_000, paired(first, 1)).unwrap();
        let learned = None;
        let device = first;
        apply(&mut s, 10_005_000, D::DeviceRevoked { device, learned }).unwrap();
        let (one, two) = (Bytes(vec![1]), Bytes(vec![2]));
        assert!(s.is_revoked(made(10_004_999), &one));
        assert!(!s.is_revoked(made(10_005_001), &one));
        assert!(!s.is_revoked(made(10_004_999), &two));
    }

    #[test]
    fn a_phone_that_was_never_here_is_revoked_only_with_its_key() {
        let mut s = state();
        let device = made(10_000_000);
        let learned = None;
        assert!(apply(&mut s, 1, D::DeviceRevoked { device, learned }).is_err());
    }
}
