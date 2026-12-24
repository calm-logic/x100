#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
use rcgen::{KeyPair, PublicKeyData, SigningKey};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use x100_proto::{BUILD, ErrorCode, PROTOCOL_VERSION, PairingOffer};

const WAIT: Duration = Duration::from_secs(30);

pub struct Phone {
    key: KeyPair,
}

impl Phone {
    pub fn new() -> Phone {
        Phone {
            key: KeyPair::generate().unwrap(),
        }
    }

    pub fn public(&self) -> String {
        STANDARD.encode(self.key.subject_public_key_info())
    }

    pub fn sign_in(&self, fingerprint: &str, challenge: &str) -> String {
        let mut message = b"x100 gateway sign-in\n".to_vec();
        message.extend(
            fingerprint
                .split(':')
                .map(|b| u8::from_str_radix(b, 16).unwrap()),
        );
        message.extend(STANDARD.decode(challenge).unwrap());
        self.sign(&message)
    }

    pub fn sign(&self, message: &[u8]) -> String {
        STANDARD.encode(self.key.sign(message).unwrap())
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

pub fn authority(offer: &PairingOffer) -> &str {
    offer.gateway.strip_prefix("wss://").unwrap()
}

pub async fn tls(offer: &PairingOffer) -> std::io::Result<TlsStream<TcpStream>> {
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

pub struct Link {
    pub socket: WebSocketStream<TlsStream<TcpStream>>,
    fingerprint: String,
    next: u64,
}

pub type Answer = Result<Value, i64>;

pub fn code(code: ErrorCode) -> Answer {
    Err(code.number())
}

impl Link {
    pub async fn signed_in(offer: &PairingOffer, phone: &Phone) -> Link {
        let mut link = Link::open(offer).await;
        assert_eq!(link.sign_in(phone).await, Ok(json!({})));
        let welcome = link.hello().await.unwrap();
        assert_eq!(welcome["protocol"], PROTOCOL_VERSION);
        assert_eq!(welcome["build"], BUILD);
        assert_ne!(welcome["pid"], 0);
        link
    }

    pub async fn open(offer: &PairingOffer) -> Link {
        let stream = tls(offer).await.expect("the gateway speaks TLS");
        let url = format!("{}/", offer.gateway);
        let (socket, _) = tokio_tungstenite::client_async(url, stream)
            .await
            .expect("the gateway upgrades");
        Link {
            socket,
            fingerprint: offer.fingerprint.clone(),
            next: 0,
        }
    }

    pub async fn send(&mut self, message: Message) {
        self.socket.send(message).await.unwrap();
    }

    pub async fn receive(&mut self) -> Option<Message> {
        tokio::time::timeout(WAIT, self.socket.next())
            .await
            .expect("the gateway answers or closes")
            .and_then(Result::ok)
    }

    pub async fn reply(&mut self) -> Value {
        loop {
            match self.receive().await.expect("an answer") {
                Message::Text(text) => return serde_json::from_str(&text).unwrap(),
                Message::Ping(_) | Message::Pong(_) => {}
                other => panic!("not an answer: {other:?}"),
            }
        }
    }

    pub async fn call(&mut self, method: &str, params: Value) -> Answer {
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

    pub async fn closed(&mut self) {
        while let Some(message) = self.receive().await {
            assert!(
                matches!(message, Message::Close(_)),
                "expected the end, got {message:?}"
            );
        }
    }

    pub async fn redeem(&mut self, secret: &str, phone: &Phone) -> Answer {
        let params = json!({"secret": secret, "name": "Pixel", "key": phone.public()});
        self.call("pair.redeem", params).await
    }

    pub async fn challenge(&mut self, phone: &Phone) -> String {
        let issued = self
            .call("auth.challenge", json!({"key": phone.public()}))
            .await
            .unwrap();
        issued["challenge"].as_str().unwrap().to_owned()
    }

    pub async fn prove(&mut self, phone: &Phone, signature: &str) -> Answer {
        let params = json!({"key": phone.public(), "signature": signature});
        self.call("auth.prove", params).await
    }

    pub async fn sign_in(&mut self, phone: &Phone) -> Answer {
        let challenge = self.challenge(phone).await;
        let signature = phone.sign_in(&self.fingerprint, &challenge);
        self.prove(phone, &signature).await
    }

    pub async fn hello(&mut self) -> Answer {
        let hello = json!({
            "build": "x100-mobile",
            "client": "x100-mobile",
            "protocol": PROTOCOL_VERSION,
            "replace_if_idle": false,
        });
        self.call("hello", hello).await
    }

    pub async fn hello_asking_to_replace(&mut self) -> Answer {
        let hello = json!({
            "build": "another",
            "client": "x100-mobile",
            "protocol": PROTOCOL_VERSION,
            "replace_if_idle": true,
        });
        self.call("hello", hello).await
    }
}
