#[path = "../../../x100-sandbox/tests/common/available.rs"]
mod available;
#[path = "../common/mod.rs"]
mod common;

use std::fs;
use std::os::unix::fs::symlink;

use common::*;
use x100_remote::{Programs, Ssh};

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
LocalForward 127.0.0.1:1 127.0.0.1:1
SendEnv SECRET_* PATH
SetEnv LEAK=yes OTHER=yes
GSSAPIDelegateCredentials yes
SessionType none
StdinNull yes
ForkAfterAuthentication yes
Match final
SendEnv LATE_*
";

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
    let known_hosts = format!("\"{}\"", data.join("known_hosts").display());
    let mut wrong = Vec::new();
    for (name, pinned) in [
        ("sendenv", vec![]),
        ("setenv", vec!["X100=1"]),
        ("sessiontype", vec!["default"]),
        ("stdinnull", vec!["no"]),
        ("forkafterauthentication", vec!["no"]),
        ("batchmode", vec!["yes"]),
        ("stricthostkeychecking", vec!["true"]),
        ("userknownhostsfile", vec![known_hosts.trim_matches('"')]),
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
        ("localforward", vec![]),
    ] {
        if values(name) != pinned {
            wrong.push(format!("{name}: {:?}", values(name)));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    let kerberos = values("gssapidelegatecredentials");
    assert!(kerberos.iter().all(|value| *value == "no"), "{kerberos:?}");
    let path = values("controlpath").concat();
    assert!(
        path.starts_with(&ssh.sockets().display().to_string()),
        "{path}"
    );
}
