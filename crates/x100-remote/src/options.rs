use std::ffi::OsString;
use std::path::Path;

use crate::address::Address;

pub(crate) const FIXED: &[(&str, &str)] = &[
    ("BatchMode", "yes"),
    ("StrictHostKeyChecking", "yes"),
    ("GlobalKnownHostsFile", "/dev/null"),
    ("KnownHostsCommand", "none"),
    ("VerifyHostKeyDNS", "no"),
    ("NoHostAuthenticationForLocalhost", "no"),
    ("UpdateHostKeys", "no"),
    ("ControlMaster", "auto"),
    ("ControlPersist", "600"),
    ("ClearAllForwardings", "yes"),
    ("ForwardAgent", "no"),
    ("ForwardX11", "no"),
    ("ForwardX11Trusted", "no"),
    ("Tunnel", "no"),
    ("PermitLocalCommand", "no"),
    ("RemoteCommand", "none"),
    ("RequestTTY", "no"),
    ("ServerAliveInterval", "15"),
    ("ServerAliveCountMax", "3"),
    ("ConnectTimeout", "10"),
    ("ConnectionAttempts", "1"),
    ("LogVerbose", "none"),
    ("SetEnv", "X100=1"),
    ("GSSAPIDelegateCredentials", "no"),
    ("SessionType", "default"),
    ("StdinNull", "no"),
    ("ForkAfterAuthentication", "no"),
    ("AddKeysToAgent", "no"),
];

pub(crate) type Pin = (&'static str, &'static str);

pub(crate) const WAYS_PAST_THE_HOST_KEY: &[Pin] = &[
    ("GSSAPIKeyExchange", "no"),
    ("NoHostAuthenticationForProxyCommand", "no"),
];

pub(crate) fn pin((name, value): (&str, &str)) -> [OsString; 2] {
    ["-o".into(), format!("{name}={value}").into()]
}

pub(crate) fn takes((name, value): Pin, stdout: &str, stderr: &str) -> Option<bool> {
    let name = name.to_lowercase();
    let pinned = stdout.lines().any(|line| line == format!("{name} {value}"));
    let unknown = stderr
        .to_lowercase()
        .contains(&format!("bad configuration option: {name}"));
    match (pinned, unknown) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

pub(crate) struct Session<'a> {
    pub(crate) config: &'a Path,
    pub(crate) log: &'a Path,
    pub(crate) log_level: &'a str,
    pub(crate) known_ways_past: &'a [Pin],
    pub(crate) known_hosts: &'a Path,
    pub(crate) sockets: &'a Path,
    pub(crate) key_digest: &'a str,
    pub(crate) address: &'a Address,
}

impl Session<'_> {
    pub(crate) fn arguments(&self, remote: &str) -> Vec<OsString> {
        let mut line = config_arguments(self.config);
        line.extend(["-E".into(), self.log.into()]);
        line.extend(FIXED.iter().copied().flat_map(pin));
        line.extend(pin(("LogLevel", self.log_level)));
        line.extend(self.known_ways_past.iter().copied().flat_map(pin));
        let sockets = escaped(self.sockets);
        let named = [
            (
                "UserKnownHostsFile",
                format!("\"{}\"", escaped(self.known_hosts)),
            ),
            (
                "ControlPath",
                format!("\"{sockets}/{}-%C\"", self.key_digest),
            ),
            ("HostKeyAlias", self.address.name_in_known_hosts()),
        ];
        for (name, value) in &named {
            line.extend(pin((name, value)));
        }
        line.extend(address_arguments(self.address));
        line.push(remote.into());
        line
    }
}

pub(crate) fn config_arguments(config: &Path) -> Vec<OsString> {
    vec!["-F".into(), config.into()]
}

pub(crate) fn config_text(owners: Option<&Path>) -> String {
    let included = match owners {
        Some(path) => format!("Include \"{}\"\n", path.display()),
        None => "Include ~/.ssh/config\nInclude /etc/ssh/ssh_config\n".to_owned(),
    };
    format!("{included}Host *\nSendEnv -*\n")
}

pub(crate) fn can_be_included(path: &Path) -> bool {
    can_be_named(path) && !path.to_string_lossy().contains(['*', '?', '[', '%'])
}

pub(crate) fn address_arguments(address: &Address) -> Vec<OsString> {
    let mut line: Vec<OsString> = Vec::new();
    if let Some(port) = address.port {
        line.extend(["-p".into(), port.to_string().into()]);
    }
    if let Some(user) = &address.user {
        line.extend(["-l".into(), user.as_str().into()]);
    }
    line.extend(["--".into(), address.host.as_str().into()]);
    line
}

pub(crate) fn can_be_named(path: &Path) -> bool {
    path.to_str().is_some_and(|text| {
        !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\\' | '$'))
    })
}

pub(crate) fn control_option(socket: &Path) -> OsString {
    format!("ControlPath=\"{}\"", escaped(socket)).into()
}

fn escaped(path: &Path) -> String {
    path.display().to_string().replace('%', "%%")
}
