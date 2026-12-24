mod common;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::*;
use futures_util::{SinkExt, StreamExt};
use rcgen::{KeyPair, PublicKeyData, SigningKey};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpStream, UnixStream};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use x100_client::{Client, ClientError, Options};
use x100_core::id::ProjectId;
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
        let env = Env::new();
        let clock = FakeClock::new(Timestamp::from_millis(START));
        let mut config = env.config();
        config.clock = Arc::new(clock.clone());
        config.fake_clock = Some(clock.clone());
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

struct Phone {
    key: KeyPair,
}

impl Phone {
    fn new() -> Phone {
        Phone {
            key: KeyPair::generate().unwrap(),
        }
    }

    fn public(&self) -> String {
        STANDARD.encode(self.key.subject_public_key_info())
    }

    fn sign(&self, challenge: &str) -> String {
        let bytes = STANDARD.decode(challenge).unwrap();
        STANDARD.encode(self.key.sign(&bytes).unwrap())
    }
}

#[derive(Debug)]
struct Pinned {
    fingerprint: String,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let seen = Sha256::digest(end_entity)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":");
        if seen != self.fingerprint {
            return Err(rustls::Error::General("another certificate".into()));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, signed, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, signed, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn authority(offer: &PairingOffer) -> &str {
    offer.gateway.strip_prefix("wss://").unwrap()
}

async fn tls(offer: &PairingOffer) -> std::io::Result<TlsStream<TcpStream>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(Pinned {
        fingerprint: offer.fingerprint.clone(),
        provider: Arc::clone(&provider),
    });
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let stream = TcpStream::connect(authority(offer)).await?;
    let name = ServerName::try_from("127.0.0.1").unwrap();
    TlsConnector::from(Arc::new(config))
        .connect(name, stream)
        .await
}

struct Link {
    socket: WebSocketStream<TlsStream<TcpStream>>,
    next: u64,
}

type Answer = Result<Value, i64>;

fn code(code: ErrorCode) -> Answer {
    Err(code.number())
}

impl Link {
    async fn signed_in(offer: &PairingOffer, phone: &Phone) -> Link {
        let mut link = Link::open(offer).await;
        assert_eq!(link.sign_in(phone).await, Ok(json!({})));
        let welcome = link.hello().await.unwrap();
        assert_eq!(welcome["protocol"], PROTOCOL_VERSION);
        assert_eq!(welcome["build"], BUILD);
        assert_ne!(welcome["pid"], 0);
        link
    }

    async fn open(offer: &PairingOffer) -> Link {
        let stream = tls(offer).await.expect("the gateway speaks TLS");
        let url = format!("{}/", offer.gateway);
        let (socket, _) = tokio_tungstenite::client_async(url, stream)
            .await
            .expect("the gateway upgrades");
        Link { socket, next: 0 }
    }

    async fn send(&mut self, message: Message) {
        self.socket.send(message).await.unwrap();
    }

    async fn receive(&mut self) -> Option<Message> {
        tokio::time::timeout(WAIT, self.socket.next())
            .await
            .expect("the gateway answers or closes")
            .and_then(Result::ok)
    }

    async fn reply(&mut self) -> Value {
        loop {
            match self.receive().await.expect("an answer") {
                Message::Text(text) => return serde_json::from_str(&text).unwrap(),
                Message::Ping(_) | Message::Pong(_) => {}
                other => panic!("not an answer: {other:?}"),
            }
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Answer {
        self.next += 1;
        let request =
            json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params});
        self.send(Message::text(request.to_string())).await;
        let reply = self.reply().await;
        assert_eq!(reply["id"], self.next, "{reply}");
        match reply["error"]["code"].as_i64() {
            Some(code) => Err(code),
            None => Ok(reply["result"].clone()),
        }
    }

    async fn closed(&mut self) {
        while let Some(message) = self.receive().await {
            assert!(
                matches!(message, Message::Close(_)),
                "expected the end, got {message:?}"
            );
        }
    }

    async fn redeem(&mut self, secret: &str, phone: &Phone) -> Answer {
        let params = json!({"secret": secret, "name": "Pixel", "key": phone.public()});
        self.call("pair.redeem", params).await
    }

    async fn challenge(&mut self, phone: &Phone) -> String {
        let issued = self
            .call("auth.challenge", json!({"key": phone.public()}))
            .await
            .unwrap();
        issued["challenge"].as_str().unwrap().to_owned()
    }

    async fn prove(&mut self, phone: &Phone, signature: &str) -> Answer {
        let params = json!({"key": phone.public(), "signature": signature});
        self.call("auth.prove", params).await
    }

    async fn sign_in(&mut self, phone: &Phone) -> Answer {
        let challenge = self.challenge(phone).await;
        self.prove(phone, &phone.sign(&challenge)).await
    }

    async fn hello(&mut self) -> Answer {
        let hello = json!({
            "build": "x100-mobile",
            "client": "x100-mobile",
            "protocol": PROTOCOL_VERSION,
            "replace_if_idle": false,
        });
        self.call("hello", hello).await
    }

    async fn hello_asking_to_replace(&mut self) -> Answer {
        let hello = json!({
            "build": "another",
            "client": "x100-mobile",
            "protocol": PROTOCOL_VERSION,
            "replace_if_idle": true,
        });
        self.call("hello", hello).await
    }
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
    let signature = phone.sign(&old);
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
async fn repeated_failures_drop_the_address_without_refusing_the_phone() {
    let d = Daemon::start().await;
    d.enable().await;
    let offer = d.offer().await;
    let phone = Phone::new();
    d.pair(&phone).await;
    for _ in 0..5 {
        let mut link = Link::open(&offer).await;
        assert_eq!(link.sign_in(&Phone::new()).await, code(ErrorCode::NotFound));
    }
    assert!(tls(&offer).await.is_err(), "a blocked address is dropped");
    d.clock.advance(Duration::from_secs(61));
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
