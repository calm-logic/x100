use std::net::UdpSocket;

pub const SEATBELT_SETS_NO_HOSTNAME: bool = cfg!(target_os = "macos");

pub const MACOS_HAS_NO_PROC: bool = cfg!(target_os = "macos");

pub const SEATBELT_SHOWS_A_FOLDERS_CHILDREN_BUT_CANNOT_LIST_IT: bool = cfg!(target_os = "macos");

const AWAY: (&str, u16) = ("192.0.2.1", 9);

const OUTWARD: &str = "outward:";

pub fn names_its_own_host(what: &str, said: &str, line: &str) {
    if SEATBELT_SETS_NO_HOSTNAME {
        return;
    }
    assert!(said.contains(line), "{what} names its own host: {said}");
}

pub fn outward_probe() -> String {
    let (host, port) = AWAY;
    format!("echo \"{OUTWARD} $(bash -c 'exec 3<>/dev/udp/{host}/{port}' 2>&1 | head -n 1)\"")
}

pub fn reaches_no_network(what: &str, out: &str) {
    let host = UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect(AWAY));
    assert!(
        host.is_ok(),
        "the host routes to {AWAY:?}, so {what} failing to shows it has no network: {host:?}"
    );
    let line = out
        .lines()
        .find(|l| l.starts_with(OUTWARD))
        .unwrap_or_else(|| panic!("{what} tried no outward connection: {out}"));
    assert!(
        line.starts_with(&format!("{OUTWARD} bash: connect: ")),
        "{what} connects to {AWAY:?}: {line}"
    );
}
