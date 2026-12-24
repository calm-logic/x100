use x100_core::id::DeviceId;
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

pub fn samples() -> Vec<Sample> {
    let device = id(DeviceId::new, 1);
    let key = Bytes(vec![4, 1, 2, 3]);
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
                key,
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
        s(RevokeDevice { device }, Done {}),
    ]
}
