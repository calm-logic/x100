use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rcgen::{PublicKeyData, SigningKey};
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
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use x100_core::bytes::Bytes;
use x100_proto::{
    BUILD, ChallengeRequest, ErrorCode, Hello, Method, PROTOCOL_VERSION, ProveChallenge, RpcError,
};

use crate::gateway::auth;
use crate::gateway::identity::{Identity, fingerprint};

const OPEN_WITHIN: Duration = Duration::from_secs(8);

const ANSWER_WITHIN: Duration = Duration::from_secs(15);

const MOST_IN: usize = 8 << 20;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Failed {
    Unreachable(String),
    Refused,
    Answered(RpcError),
}

impl Failed {
    pub(crate) fn words(&self) -> String {
        match self {
            Failed::Unreachable(why) => why.clone(),
            Failed::Refused => "it does not know this computer".into(),
            Failed::Answered(error) => error.message.clone(),
        }
    }
}

fn unreachable(why: impl ToString) -> Failed {
    Failed::Unreachable(why.to_string())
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
        if fingerprint(&Sha256::digest(end_entity).into()) != self.fingerprint {
            return Err(rustls::Error::General(
                "another computer answers there: its certificate is not the one that was linked"
                    .into(),
            ));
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

pub(crate) struct Dialed {
    socket: WebSocketStream<TlsStream<TcpStream>>,
    certificate: [u8; 32],
    next: u64,
}

pub(crate) fn authority(gateway: &str) -> Option<(&str, u16)> {
    let (host, port) = gateway.strip_prefix("wss://")?.rsplit_once(':')?;
    let port = port.parse().ok()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
    (!host.is_empty() && host.chars().all(plain)).then_some((host, port))
}

impl Dialed {
    pub(crate) async fn open(gateway: &str, fingerprint: &str) -> Result<Self, Failed> {
        tokio::time::timeout(OPEN_WITHIN, Self::connect(gateway, fingerprint))
            .await
            .unwrap_or_else(|_| Err(unreachable(format!("{gateway} does not answer"))))
    }

    async fn connect(gateway: &str, fingerprint: &str) -> Result<Self, Failed> {
        let (host, port) = authority(gateway)
            .ok_or_else(|| unreachable(format!("{gateway} is not an address")))?;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(Pinned {
            fingerprint: fingerprint.to_owned(),
            provider: Arc::clone(&provider),
        });
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(unreachable)?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        let failed = |e: std::io::Error| unreachable(format!("{gateway}: {e}"));
        let stream = TcpStream::connect((host, port)).await.map_err(failed)?;
        let name = ServerName::try_from(host.to_owned()).map_err(unreachable)?;
        let stream = TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await
            .map_err(failed)?;
        let certificate = stream
            .get_ref()
            .1
            .peer_certificates()
            .and_then(<[_]>::first)
            .map(|c| Sha256::digest(c).into())
            .ok_or_else(|| unreachable("it showed no certificate"))?;
        let limits = WebSocketConfig::default()
            .max_message_size(Some(MOST_IN))
            .max_frame_size(Some(MOST_IN));
        let (socket, _) = tokio_tungstenite::client_async_with_config(
            format!("{gateway}/"),
            stream,
            Some(limits),
        )
        .await
        .map_err(unreachable)?;
        Ok(Self {
            socket,
            certificate,
            next: 0,
        })
    }

    pub(crate) async fn sign_in(&mut self, identity: &Identity) -> Result<(), Failed> {
        let key = Bytes(identity.key.subject_public_key_info());
        let issued = self.call(ChallengeRequest { key: key.clone() }).await?;
        let challenge = issued
            .challenge
            .0
            .try_into()
            .map_err(|_| unreachable("its challenge is not 32 bytes"))?;
        let message = auth::sign_in_message(&self.certificate, &challenge);
        let signature = Bytes(identity.key.sign(&message).map_err(unreachable)?);
        self.call(ProveChallenge { key, signature })
            .await
            .map_err(|failed| match failed {
                Failed::Answered(e) if e.code == ErrorCode::NotFound => Failed::Refused,
                other => other,
            })?;
        self.call(Hello {
            protocol: PROTOCOL_VERSION,
            build: BUILD.into(),
            client: "x100d".into(),
            replace_if_idle: false,
        })
        .await?;
        Ok(())
    }

    pub(crate) async fn call<M: Method>(&mut self, params: M) -> Result<M::Result, Failed> {
        self.next += 1;
        let request = json!({
            "jsonrpc": "2.0",
            "id": self.next,
            "method": M::NAME,
            "params": params,
        });
        let answer = tokio::time::timeout(ANSWER_WITHIN, self.exchange(request))
            .await
            .map_err(|_| unreachable("it stopped answering"))??;
        serde_json::from_value(answer).map_err(|e| unreachable(format!("its answer: {e}")))
    }

    async fn exchange(&mut self, request: Value) -> Result<Value, Failed> {
        self.socket
            .send(Message::text(request.to_string()))
            .await
            .map_err(unreachable)?;
        while let Some(message) = self.socket.next().await {
            let Message::Text(text) = message.map_err(unreachable)? else {
                continue;
            };
            let mut reply: Value = serde_json::from_str(&text).map_err(unreachable)?;
            if reply["id"] != self.next {
                continue;
            }
            if let Ok(error) = serde_json::from_value(reply["error"].take()) {
                return Err(Failed::Answered(error));
            }
            return Ok(reply["result"].take());
        }
        Err(unreachable("it closed the connection"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_a_plain_host_and_a_port() {
        assert_eq!(
            authority("wss://pc.example.ts.net:8443"),
            Some(("pc.example.ts.net", 8443))
        );
        for bad in [
            "ws://pc:8443",
            "wss://pc",
            "wss://:8443",
            "wss://pc:99999",
            "wss://user@pc:8443",
            "wss://pc/path:8443",
        ] {
            assert_eq!(authority(bad), None, "{bad}");
        }
    }
}
