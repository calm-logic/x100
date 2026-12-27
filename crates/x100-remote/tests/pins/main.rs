#[path = "../../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "../common/mod.rs"]
mod common;

use std::fs;
use std::io::Write;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::num::NonZeroU16;
use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::*;
use x100_remote::{Address, Programs, Ssh, Unreachable};

const RESOLVE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/pins/resolve.sh");

const CARELESS: &str = "
Host *
BatchMode no
StrictHostKeyChecking no
UserKnownHostsFile /dev/null
GlobalKnownHostsFile /etc/hosts
KnownHostsCommand /bin/true
VerifyHostKeyDNS yes
NoHostAuthenticationForLocalhost yes
UpdateHostKeys yes
HostKeyAlias elsewhere
ControlMaster no
ControlPersist no
ControlPath none
ForwardAgent yes
ForwardX11 yes
ForwardX11Trusted yes
Tunnel yes
PermitLocalCommand yes
LocalCommand /bin/true
RemoteCommand /bin/true
RequestTTY force
ServerAliveInterval 0
ServerAliveCountMax 99
ConnectTimeout 999
ConnectionAttempts 9
LogLevel QUIET
LogVerbose kex.c:*:*
LocalForward 127.0.0.1:1 127.0.0.1:1
SendEnv SECRET_* PATH
SetEnv LEAK=yes OTHER=yes
GSSAPIDelegateCredentials yes
IgnoreUnknown Fancy,GSSAPIKeyExchange,NoHostAuthenticationForProxyCommand
NoHostAuthenticationForProxyCommand yes
GSSAPIKeyExchange yes
Fancy yes
AddKeysToAgent ask
DynamicForward 127.0.0.1:1
RemoteForward 127.0.0.1:1 127.0.0.1:1
SessionType none
StdinNull yes
ForkAfterAuthentication yes
Match final
SendEnv LATE_*
";

const PINNED: &[&str] = &[
    "addkeystoagent",
    "batchmode",
    "clearallforwardings",
    "connectionattempts",
    "connecttimeout",
    "controlmaster",
    "controlpath",
    "controlpersist",
    "dynamicforward",
    "forkafterauthentication",
    "forwardagent",
    "forwardx11",
    "forwardx11trusted",
    "globalknownhostsfile",
    "gssapidelegatecredentials",
    "gssapikeyexchange",
    "hostkeyalias",
    "knownhostscommand",
    "localforward",
    "loglevel",
    "logverbose",
    "nohostauthenticationforlocalhost",
    "nohostauthenticationforproxycommand",
    "permitlocalcommand",
    "remotecommand",
    "remoteforward",
    "requesttty",
    "sendenv",
    "serveralivecountmax",
    "serveraliveinterval",
    "sessiontype",
    "setenv",
    "stdinnull",
    "stricthostkeychecking",
    "tunnel",
    "updatehostkeys",
    "userknownhostsfile",
    "verifyhostkeydns",
];

const THE_WAY_TO_THE_MACHINE: &[&str] = &[
    "addressfamily",
    "applemultipath",
    "bindaddress",
    "bindinterface",
    "canonicaldomains",
    "canonicalizefallbacklocal",
    "canonicalizehostname",
    "canonicalizemaxdots",
    "canonicalizepermittedcnames",
    "channeltimeout",
    "compression",
    "gssapitrustdns",
    "host",
    "hostname",
    "ignoreunknown",
    "ipqos",
    "obscurekeystroketiming",
    "port",
    "proxycommand",
    "proxyjump",
    "proxyusefdpass",
    "rekeylimit",
    "syslogfacility",
    "tcpkeepalive",
    "user",
];

const HOW_THE_OWNER_PROVES_WHO_THEY_ARE: &[&str] = &[
    "certificatefile",
    "enablesshkeysign",
    "gssapiauthentication",
    "hostbasedacceptedalgorithms",
    "hostbasedauthentication",
    "identitiesonly",
    "identityagent",
    "identityfile",
    "kbdinteractiveauthentication",
    "numberofpasswordprompts",
    "passwordauthentication",
    "pkcs11provider",
    "preferredauthentications",
    "pubkeyacceptedalgorithms",
    "pubkeyauthentication",
    "securitykeyprovider",
];

const ALGORITHMS_OR_STRICTER_CHECKS_OF_THE_HOST_KEY: &[&str] = &[
    "casignaturealgorithms",
    "checkhostip",
    "ciphers",
    "hostkeyalgorithms",
    "kexalgorithms",
    "macs",
    "requiredrsasize",
    "revokedhostkeys",
    "warnweakcrypto",
];

const WITHOUT_EFFECT_BESIDE_THE_PINS: &[&str] = &[
    "enableescapecommandline",
    "escapechar",
    "exitonforwardfailure",
    "fingerprinthash",
    "forwardx11timeout",
    "gatewayports",
    "gssapikexalgorithms",
    "gssapirenewalforcesrekey",
    "hashknownhosts",
    "localcommand",
    "permitremoteopen",
    "streamlocalbindmask",
    "streamlocalbindunlink",
    "tunneldevice",
    "visualhostkey",
    "xauthlocation",
];

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_option_x100_relies_on_holds_against_a_config_that_says_otherwise() {
    if available::installed("ssh").is_none() {
        return;
    }
    let mac = Mac::new().await;
    let bin = mac.folder.path().join("resolving");
    fs::create_dir(&bin).unwrap();
    symlink(RESOLVE, bin.join("ssh")).unwrap();
    let config = mac.folder.path().join("careless config");
    fs::write(&config, CARELESS).unwrap();
    let ssh = Ssh::open(&mac.folder.path().join("data"))
        .unwrap()
        .with_programs(Programs::in_folder(&bin))
        .with_config(config);
    assert!(ssh.probe(&mac.target).await.is_err());

    let resolved = fs::read_to_string(bin.join("resolved")).unwrap();
    let values = |name: &str| -> Vec<&str> {
        resolved
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(key, _)| *key == name)
            .map(|(_, value)| value)
            .collect()
    };
    let data = mac.folder.path().join("data/ssh");
    let known_hosts = fs::read_to_string(bin.join("pin")).unwrap();
    let pin = std::path::Path::new(&known_hosts);
    assert_eq!(pin.parent(), Some(data.as_path()));
    assert_ne!(pin, data.join("known_hosts"));
    assert!(!pin.exists(), "the session file should be gone");
    let mut wrong = Vec::new();
    for (name, pinned) in [
        ("sendenv", vec![]),
        ("setenv", vec!["X100=1"]),
        ("sessiontype", vec!["default"]),
        ("stdinnull", vec!["no"]),
        ("forkafterauthentication", vec!["no"]),
        ("batchmode", vec!["yes"]),
        ("stricthostkeychecking", vec!["true"]),
        ("userknownhostsfile", vec![known_hosts.as_str()]),
        ("globalknownhostsfile", vec!["/dev/null"]),
        ("knownhostscommand", vec![]),
        ("verifyhostkeydns", vec!["false"]),
        ("nohostauthenticationforlocalhost", vec!["no"]),
        ("updatehostkeys", vec!["false"]),
        ("hostkeyalias", vec!["mini.local"]),
        ("controlmaster", vec!["auto"]),
        ("controlpersist", vec!["600"]),
        ("forwardagent", vec!["no"]),
        ("forwardx11", vec!["no"]),
        ("forwardx11trusted", vec!["no"]),
        ("tunnel", vec!["false"]),
        ("permitlocalcommand", vec!["no"]),
        ("remotecommand", vec![]),
        ("requesttty", vec!["false"]),
        ("serveraliveinterval", vec!["15"]),
        ("serveralivecountmax", vec!["3"]),
        ("connecttimeout", vec!["10"]),
        ("connectionattempts", vec!["1"]),
        ("loglevel", vec!["ERROR"]),
        ("logverbose", vec!["none"]),
        ("localforward", vec![]),
        ("remoteforward", vec![]),
        ("dynamicforward", vec![]),
        ("addkeystoagent", vec!["false"]),
    ] {
        if values(name) != pinned {
            wrong.push(format!("{name}: {:?}", values(name)));
        }
    }
    for name in [
        "gssapidelegatecredentials",
        "gssapikeyexchange",
        "nohostauthenticationforproxycommand",
    ] {
        if values(name).iter().any(|value| *value != "no") {
            wrong.push(format!("{name}: {:?}", values(name)));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    let judged = [
        PINNED,
        THE_WAY_TO_THE_MACHINE,
        HOW_THE_OWNER_PROVES_WHO_THEY_ARE,
        ALGORITHMS_OR_STRICTER_CHECKS_OF_THE_HOST_KEY,
        WITHOUT_EFFECT_BESIDE_THE_PINS,
    ]
    .concat();
    let not_judged: Vec<String> = resolved
        .lines()
        .filter_map(|line| line.split_ascii_whitespace().next())
        .map(str::to_lowercase)
        .filter(|name| !judged.contains(&name.as_str()))
        .collect();
    assert_eq!(
        not_judged,
        Vec::<String>::new(),
        "this `ssh` has options x100 has not judged: pin each one or say here why it is harmless"
    );
    let path = values("controlpath").concat();
    assert!(
        path.starts_with(&ssh.sockets().display().to_string()),
        "{path}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_turned_away_by_real_ssh_says_so_even_when_config_is_quiet() {
    if available::installed("ssh").is_none() || available::installed("ssh-keyscan").is_none() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address_on_loopback = listener.local_addr().unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let server = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let _ = stream.write_all(b"Not allowed at this time\r\n");
            let _ = stream.shutdown(Shutdown::Both);
        }
    });
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("config");
    fs::write(&config, "Host *\nLogLevel QUIET\n").unwrap();
    let ssh = Ssh::open(&folder.path().join("data"))
        .unwrap()
        .with_config(config);
    let address = Address {
        host: "127.0.0.1".parse().unwrap(),
        user: None,
        port: NonZeroU16::new(address_on_loopback.port()),
    };
    let refused = ssh.scan(&address).await;
    done.store(true, Ordering::Release);
    let _ = TcpStream::connect(address_on_loopback);
    server.join().unwrap();
    assert_eq!(refused, Err(Unreachable::TurnedAway.into()));
}
