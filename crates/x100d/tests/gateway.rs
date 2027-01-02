mod common;
mod phone;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::*;
use futures_util::StreamExt;
use phone::*;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpStream, UnixStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use x100_client::{Client, ClientError, Options};
use x100_core::action::{ActionState, Decision, Request};
use x100_core::credential::{CredentialScope, Projects};
use x100_core::fold::requested;
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::time::{FakeClock, Timestamp};
use x100_proto::*;

const START: u64 = 1_800_000_000_000;

struct Daemon {
    env: Env,
    clock: FakeClock,
    client: Client,
    stop: x100d::Stop,
    task: Option<tokio::task::JoinHandle<x100d::Ended>>,
}

impl Daemon {
    async fn start() -> Daemon {
        Daemon::start_with(|_| {}).await
    }

    async fn start_with(tune: impl FnOnce(&mut x100d::Config)) -> Daemon {
        let env = Env::new();
        let clock = FakeClock::new(Timestamp::from_millis(START));
        let mut config = env.config();
        config.clock = Arc::new(clock.clone());
        config.fake_clock = Some(clock.clone());
        tune(&mut config);
        let daemon = x100d::Daemon::start(config)
            .await
            .expect("the daemon starts");
        let stop = daemon.stop_handle();
        let task = tokio::spawn(daemon.run());
        let client = connect(&env).await;
        Daemon {
            env,
            clock,
            client,
            stop,
            task: Some(task),
        }
    }

    async fn enable(&self) -> GatewayState {
        self.set(true, Some("127.0.0.1"), Some(0)).await
    }

    async fn set(&self, enabled: bool, address: Option<&str>, port: Option<u16>) -> GatewayState {
        set_gateway(&self.client, enabled, address, port).await
    }

    async fn status(&self) -> GatewayState {
        self.client.request(GetGateway {}).await.unwrap()
    }

    async fn offer(&self) -> PairingOffer {
        self.client.request(PairGateway {}).await.unwrap()
    }

    async fn devices(&self) -> Vec<DeviceInfo> {
        self.client.request(ListDevices {}).await.unwrap().devices
    }

    async fn pair(&self, phone: &Phone) {
        pair(&self.client, phone).await;
    }
}

async fn connect(env: &Env) -> Client {
    let mut options = Options::new(env.socket(), "test");
    options.startup_timeout = STARTUP;
    Client::connect(options).await.unwrap()
}

async fn set_gateway(
    client: &Client,
    enabled: bool,
    address: Option<&str>,
    port: Option<u16>,
) -> GatewayState {
    client
        .request(SetGateway {
            enabled,
            address: address.map(Into::into),
            port,
            advertise: None,
        })
        .await
        .expect("the gateway is set")
}

async fn pair(client: &Client, phone: &Phone) {
    let offer = client.request(PairGateway {}).await.unwrap();
    let mut link = Link::open(&offer).await;
    let redeemed = link.redeem(offer.secret.expose(), phone).await;
    assert_eq!(redeemed, Ok(json!({})));
}

fn rpc_code(e: ClientError) -> ErrorCode {
    match e {
        ClientError::Rpc(e) => e.code,
        other => panic!("not a protocol error: {other}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gateway_is_off_until_it_is_turned_on() {
    let d = Daemon::start().await;
    let state = d.status().await;
    assert!(!state.enabled && !state.listening);
    assert_eq!(state.port, 8443);
    assert_eq!(state.fingerprint, None);
    assert!(!d.env.data.join("gateway").exists());
    let refused = d.client.request(PairGateway {}).await.unwrap_err();
    assert_eq!(rpc_code(refused), ErrorCode::WrongState);
    for address in [None, Some("0.0.0.0"), Some("::1"), Some("localhost")] {
        let set = SetGateway {
            enabled: true,
            address: address.map(Into::into),
            port: None,
            advertise: None,
        };
        let why = d.client.request(set).await.unwrap_err();
        assert_eq!(rpc_code(why), ErrorCode::Rejected, "{address:?}");
    }
    let advertise = SetGateway {
        enabled: true,
        address: Some("127.0.0.1".into()),
        port: Some(0),
        advertise: Some("host:1".into()),
    };
    let why = d.client.request(advertise).await.unwrap_err();
    assert_eq!(rpc_code(why), ErrorCode::Rejected);
    assert!(!d.status().await.enabled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_pairs_signs_in_and_reads_the_projects() {
    let d = Daemon::start().await;
    any_host::on_any_host(&d.client).await;
    let project = create_project(&d.client, &d.env, "phone").await;
    let state = d.enable().await;
    assert!(state.listening, "{:?}", state.problem);
    let offer = d.offer().await;
    assert_eq!(offer.expires_at, START + 120_000);
    assert_eq!(Some(&offer.fingerprint), state.fingerprint.as_ref());
    assert_eq!(offer.gateway, format!("wss://127.0.0.1:{}", state.port));
    let uri = offer.uri.expose();
    assert!(
        uri.starts_with("x100://pair?gateway=wss%3A%2F%2F127.0.0.1%3A"),
        "{uri}"
    );
    assert!(
        uri.contains(&format!("&expires={}&name=", offer.expires_at)),
        "{uri}"
    );

    let phone = Phone::new();
    d.pair(&phone).await;
    let paired = d.devices().await;
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0].name, "Pixel");
    assert!(!paired[0].connected);

    let mut link = Link::open(&offer).await;
    let early = link.hello().await.unwrap();
    assert_eq!((&early["pid"], &early["build"]), (&json!(0), &json!("")));
    let mut link = Link::signed_in(&offer, &phone).await;
    let listed = link.call("projects.list", json!({})).await.unwrap();
    assert_eq!(listed["projects"][0]["project"], json!(project));
    assert!(d.devices().await[0].connected);
    assert_eq!(d.status().await.connected, 1);
    let created = link
        .call(
            "projects.create",
            json!({"source": {"kind": "new", "name": "From the phone"}, "settings": null}),
        )
        .await
        .unwrap();
    let listed = link.call("projects.list", json!({})).await.unwrap();
    let made = listed["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["project"] == created["project"])
        .unwrap();
    assert_eq!(made["name"], "From the phone");

    let followed = link
        .call("events.subscribe", json!({"resume": null}))
        .await
        .unwrap();
    assert!(followed["snapshot"].is_object());

    let welcome = link.hello_asking_to_replace().await.unwrap();
    assert_eq!(welcome["replacing"], false);
    assert!(d.status().await.listening, "a phone never stops the daemon");

    link.send(Message::Ping(b"there".to_vec().into())).await;
    assert_eq!(
        link.receive().await,
        Some(Message::Pong(b"there".to_vec().into()))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_is_refused_before_signing_in_and_limited_after() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;

    for method in ["projects.list", "daemon.get", "no.such.method"] {
        let mut link = Link::open(&offer).await;
        assert_eq!(
            link.call(method, json!({})).await,
            code(ErrorCode::NotFound),
            "{method}"
        );
        link.closed().await;
    }

    let mut link = Link::open(&offer).await;
    assert_eq!(link.sign_in(&phone).await, Ok(json!({})));
    assert_eq!(
        link.call("projects.list", json!({})).await,
        code(ErrorCode::InvalidRequest)
    );
    link.hello().await.unwrap();
    for (method, params) in [
        ("daemon.get", json!({})),
        ("gateway.pair", json!({})),
        ("devices.list", json!({})),
        ("machines.list", json!({})),
    ] {
        assert_eq!(
            link.call(method, params).await,
            code(ErrorCode::Rejected),
            "{method}"
        );
    }
    let missing = ProjectId::from_u128(9);
    assert_eq!(
        link.call("projects.get", json!({"project": missing})).await,
        code(ErrorCode::WrongState)
    );
    assert_eq!(
        link.call("no.such.method", json!({})).await,
        code(ErrorCode::MethodNotFound)
    );
    assert_eq!(
        link.call("projects.list", json!({})).await,
        Ok(json!({"projects": []}))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_local_socket_takes_no_phone_method() {
    let d = Daemon::start().await;
    let challenge = ChallengeRequest {
        key: Bytes(vec![1]),
    };
    let why = d.client.request(challenge).await.unwrap_err();
    assert_eq!(rpc_code(why), ErrorCode::InvalidRequest);
    let prove = ProveChallenge {
        key: Bytes(vec![1]),
        signature: Bytes(vec![1]),
    };
    let why = d.client.request(prove).await.unwrap_err();
    assert_eq!(rpc_code(why), ErrorCode::InvalidRequest);
    let part = UploadImagePart {
        project: ProjectId::from_u128(1),
        name: "photo.jpg".into(),
        size: 1,
        offset: 0,
        data: Bytes(vec![1]),
    };
    let why = d.client.request(part).await.unwrap_err();
    assert_eq!(rpc_code(why), ErrorCode::InvalidRequest);
    let redeem = RedeemPairing {
        secret: Secret::new("x"),
        name: "Pixel".into(),
        key: Bytes(vec![1]),
    };
    let why = d.client.request(redeem).await.unwrap_err();
    assert_eq!(rpc_code(why), ErrorCode::InvalidRequest);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_used_secret_a_late_one_and_a_bad_signature_are_refused() {
    let d = Daemon::start().await;
    d.enable().await;
    let phone = Phone::new();
    let offer = d.offer().await;
    let mut link = Link::open(&offer).await;
    assert_eq!(
        link.redeem(offer.secret.expose(), &phone).await,
        Ok(json!({}))
    );
    let mut replay = Link::open(&offer).await;
    assert_eq!(
        replay.redeem(offer.secret.expose(), &Phone::new()).await,
        code(ErrorCode::NotFound)
    );
    replay.closed().await;

    let late = d.offer().await;
    d.clock.advance(Duration::from_secs(120));
    let mut link = Link::open(&late).await;
    assert_eq!(
        link.redeem(late.secret.expose(), &Phone::new()).await,
        code(ErrorCode::NotFound)
    );
    assert_eq!(d.devices().await.len(), 1);

    let mut link = Link::open(&offer).await;
    let old = link.challenge(&phone).await;
    let signature = phone.sign_in(&offer.fingerprint, &old);
    assert_eq!(link.prove(&phone, &signature).await, Ok(json!({})));
    assert_eq!(
        link.prove(&phone, &signature).await,
        code(ErrorCode::NotFound)
    );
    link.closed().await;

    let mut link = Link::open(&offer).await;
    link.challenge(&phone).await;
    assert_eq!(
        link.prove(&phone, &signature).await,
        code(ErrorCode::NotFound)
    );

    d.clock.advance(Duration::from_secs(120));
    let stranger = Phone::new();
    let mut link = Link::open(&offer).await;
    assert_eq!(link.sign_in(&stranger).await, code(ErrorCode::NotFound));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_signed_for_another_gateway_or_for_no_gateway_is_refused() {
    let d = Daemon::start().await;
    d.enable().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let offer = d.offer().await;

    let another = ["AB"; 32].join(":");
    let mut link = Link::open(&offer).await;
    let challenge = link.challenge(&phone).await;
    let signature = phone.sign_in(&another, &challenge);
    assert_eq!(
        link.prove(&phone, &signature).await,
        code(ErrorCode::NotFound)
    );
    link.closed().await;

    let mut link = Link::open(&offer).await;
    let challenge = link.challenge(&phone).await;
    let signature = phone.sign(&STANDARD.decode(&challenge).unwrap());
    assert_eq!(
        link.prove(&phone, &signature).await,
        code(ErrorCode::NotFound)
    );
    link.closed().await;

    Link::signed_in(&offer, &phone).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoking_a_phone_ends_its_session_and_its_sign_in() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let (phone, other) = (Phone::new(), Phone::new());
    d.pair(&phone).await;
    let device = d.devices().await[0].device;
    d.pair(&other).await;
    let mut revoked = Link::signed_in(&offer, &phone).await;
    let mut kept = Link::signed_in(&offer, &other).await;

    d.client.request(RevokeDevice { device }).await.unwrap();
    revoked.closed().await;
    assert!(kept.call("projects.list", json!({})).await.is_ok());
    let left = d.devices().await;
    assert_eq!(left.len(), 1);
    assert_ne!(left[0].device, device);
    let mut again = Link::open(&offer).await;
    assert_eq!(again.sign_in(&phone).await, code(ErrorCode::NotFound));
    let twice = d.client.request(RevokeDevice { device }).await;
    assert_eq!(rpc_code(twice.unwrap_err()), ErrorCode::NotFound);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turning_the_gateway_off_ends_every_session() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let mut link = Link::signed_in(&offer, &phone).await;
    let off = d.set(false, None, None).await;
    assert!(!off.enabled && !off.listening);
    link.closed().await;
    assert!(TcpStream::connect(authority(&offer)).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failures_through_a_forwarder_on_this_machine_do_not_lock_the_phone_out() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    for _ in 0..12 {
        let mut link = Link::open(&offer).await;
        assert_eq!(link.sign_in(&Phone::new()).await, code(ErrorCode::NotFound));
    }
    Link::signed_in(&offer, &phone).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frames_a_phone_may_not_send_end_the_connection() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;

    let mut link = Link::open(&offer).await;
    link.send(Message::binary(b"{}".to_vec())).await;
    let Some(Message::Close(Some(close))) = link.receive().await else {
        panic!("a binary frame closes the connection");
    };
    assert_eq!(close.code, CloseCode::Unsupported);

    let mut link = Link::open(&offer).await;
    link.send(Message::text(" ".repeat(64 * 1024 + 1))).await;
    let reply = link.reply().await;
    assert_eq!(reply["error"]["code"], ErrorCode::TooLarge.number());

    let mut request = format!("{}/", offer.gateway).into_client_request().unwrap();
    request
        .headers_mut()
        .insert("origin", "https://example.com".parse().unwrap());
    let stream = tls(&offer).await.unwrap();
    assert!(
        tokio_tungstenite::client_async(request, stream)
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_keeps_the_certificate_and_the_paired_phones() {
    let env = Env::new();
    let daemon = env.spawn();
    let client = connect(&env).await;
    let before = set_gateway(&client, true, Some("127.0.0.1"), Some(0)).await;
    let phone = Phone::new();
    pair(&client, &phone).await;
    let identity = env.data.join("gateway/identity.pem");
    let mode = std::fs::metadata(&identity).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    drop(client);
    drop(daemon);

    let _daemon = env.spawn();
    let client = connect(&env).await;
    let after = client.request(GetGateway {}).await.unwrap();
    assert!(after.enabled && after.listening, "{:?}", after.problem);
    assert_eq!(after.fingerprint, before.fingerprint);
    let devices = client.request(ListDevices {}).await.unwrap().devices;
    assert_eq!(devices.len(), 1);
    let offer = client.request(PairGateway {}).await.unwrap();
    Link::signed_in(&offer, &phone).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopping_the_daemon_ends_the_listener_and_its_sessions() {
    let mut d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let mut link = Link::signed_in(&offer, &phone).await;
    d.stop.now();
    d.task.take().unwrap().await.unwrap();
    link.closed().await;
    assert!(TcpStream::connect(authority(&offer)).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_corrupt_identity_is_reported_and_not_replaced() {
    let d = Daemon::start().await;
    let folder = d.env.data.join("gateway");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("identity.pem"), "broken").unwrap();
    let state = d.enable().await;
    assert!(state.enabled && !state.listening);
    let problem = state.problem.unwrap();
    assert!(problem.contains("identity.pem"), "{problem}");
    assert_eq!(
        std::fs::read_to_string(folder.join("identity.pem")).unwrap(),
        "broken"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_port_in_use_is_reported_and_tried_again() {
    let d = Daemon::start().await;
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let state = d.set(true, Some("127.0.0.1"), Some(port)).await;
    assert!(!state.listening);
    assert!(state.problem.unwrap().contains("cannot listen"));
    drop(held);
    let until = std::time::Instant::now() + WAIT;
    while !d.status().await.listening {
        assert!(std::time::Instant::now() < until, "never tried again");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(d.status().await.problem, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connected_phone_does_not_keep_the_daemon_busy() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let _link = Link::signed_in(&offer, &phone).await;
    let socket = d.env.socket();
    drop(d.client);
    let hello = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "hello",
        "params": {
            "client": "test",
            "protocol": PROTOCOL_VERSION,
            "build": "another",
            "replace_if_idle": true,
        },
    });
    let until = std::time::Instant::now() + WAIT;
    loop {
        let (read, mut write) = UnixStream::connect(&socket).await.unwrap().into_split();
        write
            .write_all(format!("{hello}\n").as_bytes())
            .await
            .unwrap();
        let line = BufReader::new(read).lines().next_line().await.unwrap();
        let reply: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let data = &reply["error"]["data"];
        if data["replacing"] == true {
            break;
        }
        assert!(std::time::Instant::now() < until, "still busy: {data}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_so_many_may_wait_unsigned_and_none_for_long() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let mut signed = Link::signed_in(&offer, &phone).await;
    let mut waiting = Vec::new();
    let until = std::time::Instant::now() + WAIT;
    while waiting.len() < 16 {
        match tls(&offer).await {
            Ok(stream) => waiting.push(stream),
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
        assert!(std::time::Instant::now() < until, "{}", waiting.len());
    }
    assert!(tls(&offer).await.is_err(), "a seventeenth is dropped");
    for mut stream in waiting {
        let mut byte = [0];
        let read = tokio::time::timeout(WAIT, stream.read(&mut byte))
            .await
            .expect("an unsigned connection is closed");
        assert!(!matches!(read, Ok(n) if n > 0));
    }
    assert!(signed.call("projects.list", json!({})).await.is_ok());
}

impl Link {
    async fn notice(&mut self) -> Value {
        let notice = self.reply().await;
        assert!(notice.get("id").is_none(), "{notice}");
        notice["params"].clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_that_follows_the_logs_learns_nothing_of_the_machine() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let credential = |name: &str| AddCredential {
        name: name.into(),
        value: Secret::new("sk-not-for-phones"),
        scope: CredentialScope {
            hosts: ["api.example.com".to_owned()].into(),
            commands: Default::default(),
            projects: Projects::All,
        },
        vault: x100_core::credential::VaultScope::Global,
    };
    d.client.request(credential("Earlier key")).await.unwrap();

    let mut link = Link::signed_in(&offer, &phone).await;
    let followed = link
        .call("events.subscribe", json!({"resume": null}))
        .await
        .unwrap();
    let held = serde_json::from_value::<Snapshot>(followed["snapshot"].clone()).unwrap();
    assert!(held.daemon.devices().next().is_none());
    assert_eq!(held.daemon.settings(), &Default::default());
    assert!(held.daemon.seq().is_some());
    let shown = followed.to_string();
    for hidden in [
        "Earlier key",
        "api.example.com",
        "127.0.0.1",
        phone.public().as_str(),
    ] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }

    let second = Phone::new();
    d.pair(&second).await;
    d.set(true, Some("127.0.0.1"), None).await;
    d.client.request(credential("Later key")).await.unwrap();
    any_host::on_any_host(&d.client).await;
    let project = create_project(&d.client, &d.env, "visible").await;
    loop {
        let notice = link.notice().await;
        let text = notice.to_string();
        assert!(!text.contains("Later key"), "{text}");
        assert!(!text.contains(&second.public()), "{text}");
        if notice["log"] != "daemon" {
            continue;
        }
        let event = &notice["envelope"]["event"];
        assert_eq!(event["project_added"]["project"], json!(project), "{text}");
        break;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_that_stops_answering_pings_is_dropped_and_one_that_answers_stays() {
    let d = Daemon::start_with(|config| {
        config.phone_ping_every = Duration::from_millis(100);
        config.phone_pong_within = Duration::from_millis(400);
    })
    .await;
    d.enable().await;
    let offer = d.offer().await;
    let (silent, lively) = (Phone::new(), Phone::new());
    d.pair(&silent).await;
    d.pair(&lively).await;
    let _silent = Link::signed_in(&offer, &silent).await;
    let mut lively = Link::signed_in(&offer, &lively).await;
    assert_eq!(d.status().await.connected, 2);

    let mut pings = 0;
    let until = std::time::Instant::now() + Duration::from_millis(1500);
    while std::time::Instant::now() < until {
        if let Ok(message) =
            tokio::time::timeout(Duration::from_millis(100), lively.socket.next()).await
        {
            assert!(matches!(message, Some(Ok(Message::Ping(_)))), "{message:?}");
            pings += 1;
        }
    }
    assert!(pings >= 5, "{pings}");
    assert_eq!(d.status().await.connected, 1);
    assert!(lively.call("projects.list", json!({})).await.is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_too_big_for_a_phone_is_refused_or_ends_the_connection() {
    let d = Daemon::start().await;
    any_host::on_any_host(&d.client).await;
    let project = create_project(&d.client, &d.env, "big").await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let chat = |bytes: usize| SendChat {
        target: None,
        project,
        body: "x".repeat(bytes),
        attachments: Vec::new(),
        in_reply_to: None,
        pick: None,
    };

    let mut follower = Link::signed_in(&offer, &phone).await;
    follower
        .call("events.subscribe", json!({"resume": null}))
        .await
        .unwrap();
    d.client.request(chat(9 * 1024 * 1024)).await.unwrap();
    let code = loop {
        match follower.receive().await.expect("a close frame") {
            Message::Close(Some(close)) => break close.code,
            Message::Text(text) => assert!(text.len() <= 8 * 1024 * 1024),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(code, CloseCode::Size);

    let mut link = Link::signed_in(&offer, &phone).await;
    let page = json!({"order": "oldest_first", "after": null, "limit": 500});
    let params = json!({"log": {"project": project}, "page": page});
    assert_eq!(
        link.call("events.read", params).await,
        Err(ErrorCode::TooLarge.number())
    );
    assert!(link.call("projects.list", json!({})).await.is_ok());
}

const ASKS_FOR_A_PATH: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "PLEASE-ASK" }
repeat = true
steps = [{ call = { request_access = { path = "%OUTSIDE%", access = "read_write", reason = "For the work." } } }]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_can_give_the_agents_no_path() {
    let outside = tempfile::tempdir().unwrap();
    let folder = outside.path().canonicalize().unwrap();
    let script = ASKS_FOR_A_PATH.replace("%OUTSIDE%", &folder.display().to_string());
    let d = Daemon::start_with(|config| {
        let scripts = config.scripts_dir.as_ref().unwrap();
        std::fs::write(scripts.join("fake.toml"), script).unwrap();
    })
    .await;
    any_host::on_any_host(&d.client).await;
    let project = create_project(&d.client, &d.env, "paths").await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let mut link = Link::signed_in(&offer, &phone).await;
    let chat = |body: String| json!({"project": project, "body": body, "attachments": [], "in_reply_to": null});
    let grants = || d.client.project(project).unwrap().grants().count();

    let named = chat(format!("look at @{}", folder.display()));
    assert_eq!(
        link.call("chat.send", named).await,
        code(ErrorCode::Rejected)
    );
    assert_eq!(grants(), 0);

    link.call("chat.send", chat("PLEASE-ASK".into()))
        .await
        .unwrap();
    let action = d
        .client
        .wait_for(STARTUP, |s| {
            s.projects.get(&project)?.actions().find_map(|a| {
                (a.state == ActionState::Held && requested(a).is_some()).then_some(a.action.id)
            })
        })
        .await
        .expect("the request is held");
    let of = json!({"project": project});
    assert!(link.call("tasks.list", of.clone()).await.unwrap()["tasks"].is_array());
    let chat = link.call("chat.overview", of).await.unwrap();
    let lead = d.client.project(project).unwrap().project().unwrap().lead;
    assert_eq!(chat["lead"], json!(lead));
    assert!(chat["run"].is_string(), "{chat}");
    let nowhere = json!({"project": ProjectId::from_u128(9)});
    for method in ["tasks.list", "chat.overview"] {
        assert_eq!(
            link.call(method, nowhere.clone()).await,
            code(ErrorCode::WrongState)
        );
    }
    let waits = link.call("waiting.list", json!({})).await.unwrap();
    let [item] = &waits["waiting"].as_array().unwrap()[..] else {
        panic!("one thing waits: {waits}");
    };
    assert_eq!(item["name"], "paths");
    assert_eq!(item["label"], "Held action");
    assert_eq!(item["waiting"]["kind"]["held"]["action"], json!(action));
    assert_eq!(item["asks_for_a_path"], true);
    let rated = d.client.project(project).unwrap();
    let rated = rated
        .action(action)
        .unwrap()
        .classification
        .clone()
        .unwrap();
    assert_eq!(
        (&item["risk"], &item["why"]),
        (&json!(rated.risk), &json!(rated.why))
    );
    let title = item["title"].as_str().unwrap();
    assert!(title.contains(&folder.display().to_string()), "{title}");

    let decide =
        |decision: Decision| json!({"project": project, "action": action, "decision": decision});
    assert_eq!(
        link.call("actions.decide", decide(Decision::Approved))
            .await,
        code(ErrorCode::Rejected)
    );
    let held = |state: ActionState| {
        let project = d.client.project(project).unwrap();
        project.action(action).unwrap().state == state
    };
    assert!(held(ActionState::Held));
    assert_eq!(grants(), 0);
    link.call("actions.decide", decide(Decision::Denied))
        .await
        .unwrap();
    d.client
        .wait_for(STARTUP, |s| {
            let action = s.projects.get(&project)?.action(action)?;
            (action.state == ActionState::Denied).then_some(())
        })
        .await
        .expect("a phone may deny it");
    assert_eq!(grants(), 0);
    let waits = link.call("waiting.list", json!({})).await.unwrap();
    assert_eq!(waits, json!({"waiting": []}));
}

const WRITES_A_CREDENTIAL_FILE: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A task for you: Write the site" }
repeat = true
steps = [
  { write = ".env", content = "SITE_NAME=fernleaf\n" },
  { write = "site.html", content = "<h1>Fernleaf</h1>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Site written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { task = { raise = { title = "One page", ask = "One page.", attachments = [], specs = ["specs/request.md#request"] } } } },
  { call = { delegate = { name = "Site", task = { new = { title = "Write the site", ask = "One page.", attachments = [] } }, effort = "low" } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_reads_a_merge_without_the_lines_of_a_credential_file() {
    let d = Daemon::start_with(|config| {
        let scripts = config.scripts_dir.as_ref().unwrap();
        std::fs::write(scripts.join("fake.toml"), WRITES_A_CREDENTIAL_FILE).unwrap();
    })
    .await;
    any_host::on_any_host(&d.client).await;
    let project = create_project(&d.client, &d.env, "fernleaf").await;
    d.client
        .change_setting(project, SettingChange::MergeReview(Some(true)))
        .await
        .unwrap();
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let mut link = Link::signed_in(&offer, &phone).await;
    d.client
        .send_chat(project, "Ship it", vec![], None)
        .await
        .unwrap();
    let task = d
        .client
        .wait_for(STARTUP, |s| {
            let p = s.projects.get(&project)?;
            p.held_actions().find_map(|a| match a.action.request {
                Request::Merge { task, .. } => task,
                _ => None,
            })
        })
        .await
        .expect("the merge is held");

    let of = json!({"project": project, "task": task, "page": 0});
    let diff = link.call("merges.diff", of).await.unwrap();
    let body = |path: &str| {
        let files = diff["files"].as_array().unwrap();
        files.iter().find(|f| f["path"] == path).unwrap()["body"].clone()
    };
    assert_eq!(body(".env"), "credentials");
    assert!(body("site.html")["hunks"].is_array(), "{diff}");
    assert!(!diff.to_string().contains("SITE_NAME"), "{diff}");

    let whole = d.client.merge_diff(project, task, 0).await.unwrap();
    let whole = serde_json::to_string(&whole).unwrap();
    assert!(whole.contains("SITE_NAME"), "the desktop shows it: {whole}");
}

const READS_THE_PHOTO: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { call = { read_file = { file = "{{input:Attached}}" } }, save = "read" },
  { text = "{{read}}" },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

const PART: usize = 45_000;

fn image_parts(project: ProjectId, name: &str, bytes: &[u8]) -> Vec<Value> {
    bytes
        .chunks(PART)
        .enumerate()
        .map(|(i, data)| {
            json!({
                "project": project,
                "name": name,
                "size": bytes.len(),
                "offset": i * PART,
                "data": STANDARD.encode(data),
            })
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_sends_a_photo_in_parts_and_the_lead_reads_it() {
    const SEND: &str = "files.upload_image_part";
    let d = Daemon::start_with(|config| {
        let scripts = config.scripts_dir.as_ref().unwrap();
        std::fs::write(scripts.join("fake.toml"), READS_THE_PHOTO).unwrap();
    })
    .await;
    any_host::on_any_host(&d.client).await;
    let project = create_project(&d.client, &d.env, "photos").await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let mut link = Link::signed_in(&offer, &phone).await;

    let photo = [b"\xff\xd8\xff".as_slice(), &[7; 2 * PART]].concat();
    let parts = image_parts(project, "photo.jpg", &photo);
    let [first, second, last] = &parts[..] else {
        panic!("three parts: {}", parts.len());
    };
    let waits = Ok(json!({"file": null}));
    assert_eq!(link.call(SEND, first.clone()).await, waits);
    let mut other = Link::signed_in(&offer, &phone).await;
    assert_eq!(
        other.call(SEND, second.clone()).await,
        code(ErrorCode::WrongState)
    );
    assert_eq!(link.call(SEND, second.clone()).await, waits);
    let file = link.call(SEND, last.clone()).await.unwrap()["file"].clone();
    assert_eq!(file["media_type"], "image/jpeg");
    assert_eq!(file["size"], json!(photo.len()));

    let read = json!({"project": project, "file": file["id"]});
    let content = link.call("files.read", read).await.unwrap();
    assert_eq!(content["data"], json!(STANDARD.encode(&photo)));

    let chat = json!({
        "project": project, "body": "", "attachments": [file["id"]], "in_reply_to": null,
    });
    link.call("chat.send", chat).await.unwrap();
    let answer = d
        .client
        .wait_for(STARTUP, |s| {
            let p = s.projects.get(&project)?;
            p.messages()
                .map(|m| m.message.body.clone())
                .find(|body| body.contains("photo.jpg"))
        })
        .await
        .expect("the lead answers");
    assert!(answer.contains("The image follows."), "{answer}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_sends_and_reads_no_file_but_an_image() {
    let d = Daemon::start().await;
    any_host::on_any_host(&d.client).await;
    let project = create_project(&d.client, &d.env, "photos").await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    let mut link = Link::signed_in(&offer, &phone).await;
    let files = || d.client.project(project).unwrap().files().count();

    for name in ["notes.txt", "photo.jpg"] {
        let part = image_parts(project, name, b"SITE_NAME=fernleaf").remove(0);
        assert_eq!(
            link.call("files.upload_image_part", part).await,
            code(ErrorCode::Rejected)
        );
    }
    assert_eq!(files(), 0);

    let text = d
        .client
        .request(UploadFile {
            project,
            name: "photo.png".into(),
            media_type: "image/png".into(),
            data: Bytes(b"SITE_NAME=fernleaf".to_vec()),
        })
        .await
        .unwrap();
    let read = json!({"project": project, "file": text.file.id});
    assert_eq!(
        link.call("files.read", read).await,
        code(ErrorCode::Rejected)
    );
}
