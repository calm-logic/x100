use std::fmt::Write;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};
use x100_core::time::Timestamp;

pub(crate) const TTL: Duration = Duration::from_secs(120);

const SECRET_LEN: usize = 32;

const NAME_UNITS: usize = 100;

#[derive(Default)]
pub(crate) struct Pairing {
    live: Option<([u8; 32], Timestamp)>,
}

impl Pairing {
    pub(crate) fn issue(
        &mut self,
        now: Timestamp,
    ) -> Result<(String, Timestamp), getrandom::Error> {
        let mut bytes = [0; SECRET_LEN];
        getrandom::fill(&mut bytes)?;
        let secret = STANDARD.encode(bytes);
        let expires = now + TTL;
        self.live = Some((digest(&secret), expires));
        Ok((secret, expires))
    }

    pub(crate) fn redeem(&mut self, presented: &str, now: Timestamp) -> bool {
        let Some((live, expires)) = self.live else {
            return false;
        };
        if now >= expires || live != digest(presented) {
            return false;
        }
        self.live = None;
        true
    }

    pub(crate) fn clear(&mut self) {
        self.live = None;
    }
}

fn digest(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

pub(crate) fn device_name(name: &str) -> Option<&str> {
    let name = name.trim();
    (1..=NAME_UNITS)
        .contains(&name.encode_utf16().count())
        .then_some(name)
}

pub(crate) fn daemon_name(host: &str) -> String {
    let mut units = 0;
    let name: String = host
        .trim()
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= NAME_UNITS
        })
        .collect();
    let name = name.trim_end();
    if name.is_empty() {
        "x100".into()
    } else {
        name.into()
    }
}

pub(crate) fn this_computer() -> String {
    let machine = nix::unistd::gethostname().unwrap_or_default();
    daemon_name(&machine.to_string_lossy())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LinkCode {
    pub(crate) gateway: String,
    pub(crate) fingerprint: String,
    pub(crate) secret: String,
}

pub(crate) fn read_link(code: &str) -> Option<LinkCode> {
    let query = code.trim().strip_prefix(LINK)?.strip_prefix('?')?;
    let field = |name: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(field, _)| *field == name)
            .and_then(|(_, value)| plain(value))
    };
    Some(LinkCode {
        gateway: field("gateway")?,
        fingerprint: field("fingerprint")?,
        secret: field("secret")?,
    })
}

fn plain(component: &str) -> Option<String> {
    let mut parts = component.split('%');
    let mut out = parts.next()?.as_bytes().to_vec();
    for part in parts {
        out.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        out.extend(part[2..].bytes());
    }
    String::from_utf8(out).ok()
}

pub(crate) const PAIR: &str = "x100://pair";

pub(crate) const LINK: &str = "x100://link";

pub(crate) fn uri(
    kind: &str,
    gateway: &str,
    fingerprint: &str,
    secret: &str,
    expires: Timestamp,
    name: &str,
) -> String {
    let fields = [
        ("gateway", gateway),
        ("fingerprint", fingerprint),
        ("secret", secret),
        ("expires", &expires.as_millis().to_string()),
        ("name", name),
    ];
    let query = fields
        .map(|(field, value)| format!("{field}={}", component(value)))
        .join("&");
    format!("{kind}?{query}")
}

fn component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> Timestamp {
        Timestamp::from_millis(secs * 1000)
    }

    #[test]
    fn a_secret_pairs_once_before_it_expires() {
        let mut pairing = Pairing::default();
        let (secret, expires) = pairing.issue(at(10)).unwrap();
        assert_eq!(expires, at(130));
        assert_eq!(STANDARD.decode(&secret).unwrap().len(), SECRET_LEN);
        assert!(!pairing.redeem("wrong", at(11)));
        assert!(pairing.redeem(&secret, at(129)));
        assert!(!pairing.redeem(&secret, at(129)));
    }

    #[test]
    fn an_expired_or_replaced_secret_pairs_nothing() {
        let mut pairing = Pairing::default();
        let (first, _) = pairing.issue(at(0)).unwrap();
        assert!(!pairing.redeem(&first, at(120)));
        let (second, _) = pairing.issue(at(200)).unwrap();
        assert!(!pairing.redeem(&first, at(201)));
        assert!(pairing.redeem(&second, at(201)));
    }

    #[test]
    fn the_address_encodes_values_as_encode_uri_component_does() {
        assert_eq!(
            uri(
                PAIR,
                "wss://10.0.0.2:8443",
                "AB:CD",
                "a+b/c=",
                at(1),
                "Ann's é x100!"
            ),
            "x100://pair?gateway=wss%3A%2F%2F10.0.0.2%3A8443&fingerprint=AB%3ACD\
             &secret=a%2Bb%2Fc%3D&expires=1000&name=Ann's%20%C3%A9%20x100!"
        );
    }

    #[test]
    fn a_link_code_is_read_back_and_anything_else_is_not_one() {
        let code = uri(LINK, "wss://pc.example:8443", "AB:CD", "a+b/c=", at(1), "é");
        assert_eq!(
            read_link(&format!("  {code}\n")),
            Some(LinkCode {
                gateway: "wss://pc.example:8443".into(),
                fingerprint: "AB:CD".into(),
                secret: "a+b/c=".into(),
            })
        );
        for bad in [
            "",
            "x100://link",
            "x100://link?gateway=a&fingerprint=b",
            "x100://link?gateway=%&fingerprint=b&secret=c",
            "x100://link?gateway=%é&fingerprint=b&secret=c",
            &code.replace("link", "pair"),
        ] {
            assert_eq!(read_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_name_holds_a_hundred_utf16_units() {
        assert_eq!(device_name("  Pixel 9 "), Some("Pixel 9"));
        assert_eq!(device_name("   "), None);
        assert!(device_name(&"a".repeat(100)).is_some());
        assert_eq!(device_name(&"a".repeat(101)), None);
        assert_eq!(device_name(&"\u{1F600}".repeat(51)), None);
        assert_eq!(
            daemon_name(&"\u{1F600}".repeat(60)).encode_utf16().count(),
            100
        );
        assert_eq!(daemon_name(" "), "x100");
    }
}
