use x100_core::id::{AgentId, ComputerId, DeviceId, MessageId, ProjectId};
use x100_core::outside::{Outside, ProjectAgents, ReachableAgent};
use x100_proto::*;

use super::{Sample, at, id, s};

const FINGERPRINT: &str = "9F:86:D0:81:88:4C:7D:65:9A:2F:EA:A0:C5:5A:D0:15:A3:BF:4F:1B:2B:0B:82:2C:D1:5D:6C:15:B0:F0:0A:08";

fn state(enabled: bool) -> GatewayState {
    GatewayState {
        enabled,
        address: Some("192.168.1.20".into()),
        port: 8443,
        advertise: None,
        listening: enabled,
        problem: None,
        fingerprint: enabled.then(|| FINGERPRINT.into()),
        connected: 0,
    }
}

fn revoked(n: u64) -> RevokedPhone {
    RevokedPhone {
        device: id(DeviceId::new, n),
        key: Bytes(vec![4, 1, 2, 3]),
        at: at(1),
    }
}

pub fn samples() -> Vec<Sample> {
    let device = id(DeviceId::new, 1);
    let key = Bytes(vec![4, 1, 2, 3]);
    let computer = id(ComputerId::new, 1);
    let project = id(ProjectId::new, 1);
    let to = id(AgentId::new, 1);
    let mac = ComputerInfo {
        computer,
        name: "mac".into(),
        gateway: "wss://192.168.1.21:8443".into(),
        fingerprint: FINGERPRINT.into(),
        linked_at: at(1),
        reachable: true,
        problem: None,
    };
    let secret = "q83vEjRWeJCrze8SNFZ4kKvN7xI0VniQq83vEjRWeJA=";
    vec![
        s(GetGateway {}, state(true)),
        s(
            SetGateway {
                enabled: true,
                address: Some("192.168.1.20".into()),
                port: Some(8443),
                advertise: None,
            },
            state(true),
        ),
        s(
            PairGateway {},
            PairingOffer {
                secret: Secret::new(secret),
                expires_at: 1_794_387_720_000,
                gateway: "wss://192.168.1.20:8443".into(),
                fingerprint: FINGERPRINT.into(),
                name: "laptop".into(),
                uri: Secret::new("x100://pair?gateway=wss%3A%2F%2F192.168.1.20%3A8443"),
            },
        ),
        s(
            RedeemPairing {
                secret: Secret::new(secret),
                name: "Pixel 9".into(),
                key: key.clone(),
            },
            Done {},
        ),
        s(
            ChallengeRequest { key: key.clone() },
            ChallengeIssued {
                challenge: Bytes(vec![7; 32]),
            },
        ),
        s(
            ProveChallenge {
                key: key.clone(),
                signature: Bytes(vec![48, 6, 2, 1, 1, 2, 1, 1]),
            },
            Done {},
        ),
        s(
            ListDevices {},
            DeviceList {
                devices: vec![DeviceInfo {
                    device,
                    name: "Pixel 9".into(),
                    paired_at: at(1),
                    connected: true,
                }],
            },
        ),
        s(
            RevokeDevice { device },
            RevokedDevice {
                still_accepted_on: vec!["mac".into()],
            },
        ),
        s(
            ListComputers {},
            ComputerList {
                name: "laptop".into(),
                computers: vec![mac.clone()],
            },
        ),
        s(
            InviteComputer {},
            PairingOffer {
                secret: Secret::new(secret),
                expires_at: 1_794_387_720_000,
                gateway: "wss://192.168.1.20:8443".into(),
                fingerprint: FINGERPRINT.into(),
                name: "laptop".into(),
                uri: Secret::new("x100://link?gateway=wss%3A%2F%2F192.168.1.20%3A8443"),
            },
        ),
        s(
            LinkComputer {
                code: Secret::new("x100://link?gateway=wss%3A%2F%2F192.168.1.21%3A8443"),
            },
            mac,
        ),
        s(UnlinkComputer { computer }, Done {}),
        s(
            JoinComputer {
                secret: Secret::new(secret),
                name: "laptop".into(),
                key: key.clone(),
                gateway: "wss://192.168.1.20:8443".into(),
                fingerprint: FINGERPRINT.into(),
            },
            ComputerJoined {
                name: "mac".into(),
                key: key.clone(),
            },
        ),
        s(
            ReadComputer {
                gateway: "wss://192.168.1.20:8443".into(),
                revoked: vec![revoked(3)],
            },
            ComputerView {
                name: "mac".into(),
                phones: vec![SharedPhone {
                    device,
                    name: "Pixel 9".into(),
                    key,
                }],
                revoked: vec![id(DeviceId::new, 2)],
                revoked_phones: vec![revoked(2)],
                refuses: vec![id(DeviceId::new, 3)],
                projects: vec![ProjectAgents {
                    project,
                    name: "Fernleaf".into(),
                    paused: false,
                    agents: vec![ReachableAgent {
                        agent: to,
                        name: "Lead".into(),
                        lead: true,
                        working: false,
                        on: Some("Opening hours".into()),
                    }],
                }],
            },
        ),
        s(
            OutsideMessage {
                id: id(MessageId::new, 1),
                from: id(AgentId::new, 2),
                sender: Outside {
                    computer: None,
                    project,
                    project_name: "Harbour".into(),
                    agent_name: "Lead".into(),
                },
                to,
                body: "Which port does the API listen on?".into(),
                in_reply_to: None,
            },
            Done {},
        ),
        s(LeaveComputer {}, Done {}),
    ]
}
