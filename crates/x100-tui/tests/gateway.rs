mod common;
#[path = "../../x100d/tests/phone/mod.rs"]
mod phone;

use std::net::TcpListener;
use std::process::{Command, Output, Stdio};

use common::*;
use phone::*;
use serde_json::json;
use x100_core::settings::DaemonSetting;
use x100_proto::{ErrorCode, PairingOffer, SetDaemonSetting};

const X100: &str = env!("CARGO_BIN_EXE_x100");

fn x100(run: &Run, args: &[&str]) -> Output {
    Command::new(X100)
        .arg("--socket")
        .arg(run.daemon.socket())
        .args(args)
        .env_remove("X100_PROJECT")
        .stdin(Stdio::null())
        .output()
        .expect("x100 runs")
}

fn printed(run: &Run, args: &[&str]) -> String {
    let output = x100(run, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn fields(line: &str) -> Vec<&str> {
    line.trim_end().split('\t').collect()
}

fn gateway_on(run: &Run) -> (String, String) {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
        .to_string();
    let on = ["gateway", "on", "--address", "127.0.0.1", "--port", &port];
    let shown = printed(run, &on);
    (port, shown)
}

fn unescape(value: &str) -> String {
    let mut parts = value.split('%');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let byte = u8::from_str_radix(&part[..2], 16).expect("two hex digits");
        out.push(char::from(byte));
        out.push_str(&part[2..]);
    }
    out
}

fn run_without_sandbox(run: &Run, on: bool) {
    run.rt
        .block_on(run.client.request(SetDaemonSetting {
            setting: DaemonSetting::RunWithoutSandbox(on),
        }))
        .unwrap();
}

fn offer_from(uri: &str) -> PairingOffer {
    let query = uri.strip_prefix("x100://pair?").expect("a pairing address");
    let value = |name: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
            .map(unescape)
            .unwrap_or_else(|| panic!("{name} in {uri}"))
    };
    serde_json::from_value(json!({
        "secret": value("secret"),
        "expires_at": value("expires").parse::<u64>().unwrap(),
        "gateway": value("gateway"),
        "fingerprint": value("fingerprint"),
        "name": value("name"),
        "uri": uri,
    }))
    .unwrap()
}

#[test]
fn a_phone_is_paired_listed_and_revoked_from_the_command_line() {
    let run = Run::start();
    assert_eq!(fields(&printed(&run, &["gateway"]))[1], "off");
    let refused = x100(&run, &["pair"]);
    assert_eq!(refused.status.code(), Some(1));

    let (port, on) = gateway_on(&run);
    assert_eq!(
        fields(&on)[..4],
        ["gateway", "listening", "127.0.0.1", port.as_str()]
    );
    assert_eq!(printed(&run, &["gateway", "status"]), on);
    assert_eq!(printed(&run, &["devices"]), "");

    run_without_sandbox(&run, true);
    assert!(printed(&run, &["pair"]).starts_with("warning\tagents run without a sandbox"));
    run_without_sandbox(&run, false);
    let shown = printed(&run, &["pair"]);
    assert!(!shown.contains("warning"), "{shown}");
    assert!(shown.contains('█'), "a QR code: {shown}");
    let uri = shown
        .lines()
        .find(|line| line.starts_with("x100://pair?"))
        .expect("the pairing address");
    assert!(shown.lines().last().unwrap().starts_with("expires\t"));
    let offer = offer_from(uri);

    let phone = Phone::new();
    let secret = offer.secret.expose().to_owned();
    let mut link = run.rt.block_on(async {
        let mut link = Link::open(&offer).await;
        assert_eq!(link.redeem(&secret, &phone).await, Ok(json!({})));
        let mut link = Link::open(&offer).await;
        assert_eq!(link.sign_in(&phone).await, Ok(json!({})));
        link
    });
    let listed = printed(&run, &["devices"]);
    let device = fields(&listed);
    assert!(device[0].starts_with("dev_"), "{listed}");
    assert_eq!((device[1], device[3]), ("Pixel", "connected"));
    assert_eq!(fields(&printed(&run, &["gateway"]))[5], "1");

    assert_eq!(
        printed(&run, &["devices", "revoke", device[0]]),
        format!("{}\trevoked\n", device[0])
    );
    run.rt.block_on(async {
        link.closed().await;
        let mut again = Link::open(&offer).await;
        assert_eq!(again.sign_in(&phone).await, code(ErrorCode::NotFound));
    });
    assert_eq!(printed(&run, &["devices"]), "");
    let twice = x100(&run, &["devices", "revoke", device[0]]);
    assert_eq!(twice.status.code(), Some(1));

    assert_eq!(fields(&printed(&run, &["gateway", "off"]))[1], "off");
}

#[test]
fn two_computers_are_linked_listed_and_unlinked_from_the_command_line() {
    let (pc, mac) = (Run::start(), Run::start());
    let refused = x100(&pc, &["computers", "link"]);
    assert_eq!(refused.status.code(), Some(1));
    let (port, _) = gateway_on(&mac);
    gateway_on(&pc);
    assert_eq!(printed(&pc, &["computers"]), "");

    run_without_sandbox(&mac, true);
    let warned = printed(&mac, &["computers", "link"]);
    assert!(warned.starts_with("warning\tagents run without a sandbox"));
    run_without_sandbox(&mac, false);
    run_without_sandbox(&pc, false);
    let shown = printed(&mac, &["computers", "link"]);
    let code = shown.lines().next().unwrap();
    assert!(code.starts_with("x100://link?"), "{shown}");
    assert!(shown.lines().last().unwrap().starts_with("expires\t"));
    let linked = printed(&pc, &["computers", "link", code]);
    let (id, name) = (fields(&linked)[0], fields(&linked)[1]);
    assert!(id.starts_with("cmp_"), "{linked}");
    let listed = printed(&pc, &["computers"]);
    let row = fields(&listed);
    assert_eq!(
        (row[0], row[1], row[3]),
        (id, name, format!("wss://127.0.0.1:{port}").as_str())
    );

    let shown = printed(&pc, &["pair"]);
    let uri = shown.lines().find(|l| l.starts_with("x100://pair?"));
    let offer = offer_from(uri.expect("the pairing address"));
    pc.rt.block_on(async {
        let mut link = Link::open(&offer).await;
        let redeemed = link.redeem(offer.secret.expose(), &Phone::new()).await;
        assert_eq!(redeemed, Ok(json!({})));
    });
    let listed = printed(&pc, &["devices"]);
    let device = fields(&listed)[0];
    printed(&mac, &["gateway", "off"]);
    let revoked = printed(&pc, &["devices", "revoke", device]);
    let (done, missed) = revoked.split_once('\n').expect("two lines");
    assert_eq!(done, format!("{device}\trevoked"));
    assert!(
        missed.starts_with(&format!("warning\t{name} has not confirmed this")),
        "{revoked}"
    );

    let unknown = x100(&pc, &["computers", "unlink", "no-such-computer"]);
    assert_eq!(unknown.status.code(), Some(1));
    assert_eq!(
        printed(&pc, &["computers", "unlink", name]),
        format!("{id}\tunlinked\n")
    );
    assert_eq!(printed(&pc, &["computers"]), "");
}
