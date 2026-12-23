#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unreachable {
    #[error(
        "The machine answered but refused SSH. On a Mac, turn on Remote Login in System Settings, General, Sharing, \
         and check the port."
    )]
    Refused,
    #[error(
        "There is no way to this machine from here. Check that it is on, that both are on the same network, and that \
         its name or address is right."
    )]
    NoRoute,
    #[error(
        "The machine did not answer in time. Check that it is on and awake and on this network, then try again."
    )]
    TimedOut,
    #[error(
        "x100 does not know this machine's host key yet. Compare its fingerprint with the one on the machine itself and \
         confirm it."
    )]
    HostKeyUnknown,
    #[error(
        "This machine's host key is not the one you confirmed. If you reinstalled it or changed its SSH keys, confirm the \
         new fingerprint. If not, another machine may be answering in its place: do not confirm."
    )]
    HostKeyChanged,
    #[error(
        "The machine accepts none of the keys x100 can use. Run `ssh-copy-id` for it once in a terminal, then try \
         again. If `ssh` already works there by hand, the key may have a passphrase or live in an SSH agent that x100's \
         daemon does not know: the daemon never asks for a passphrase, and it finds the agent only when it was started \
         with SSH_AUTH_SOCK set."
    )]
    NoKeyAccepted,
    #[error(
        "SSH connects, but the account's shell there does not run commands. Log in by hand with `ssh` and check the \
         account's login shell and its startup files."
    )]
    ShellBroken,
    #[error(
        "The machine answered and closed the connection at once. It does that for a while after several attempts in a \
         row: wait a minute, then try again."
    )]
    TurnedAway,
    #[error("ssh could not connect: {said}")]
    Ssh { said: String },
}

impl Unreachable {
    pub(crate) fn from_ssh(said: &str) -> Unreachable {
        let any = |texts: &[&str]| texts.iter().any(|text| said.contains(text));
        if any(&[
            "REMOTE HOST IDENTIFICATION HAS CHANGED",
            "host key is known for",
            "Host key verification failed",
        ]) {
            return Unreachable::HostKeyChanged;
        }
        if any(&["Permission denied (", "Too many authentication failures"]) {
            return Unreachable::NoKeyAccepted;
        }
        if any(&["Could not resolve hostname"]) {
            return Unreachable::NoRoute;
        }
        if any(&["timed out during banner exchange"]) {
            return Unreachable::TimedOut;
        }
        let while_connecting = |text: &str| {
            said.lines()
                .any(|line| line.contains("connect to host") && line.contains(text))
        };
        if while_connecting("refused") {
            return Unreachable::Refused;
        }
        if while_connecting("timed out") {
            return Unreachable::TimedOut;
        }
        if while_connecting("No route to host")
            || while_connecting("is unreachable")
            || while_connecting("Host is down")
        {
            return Unreachable::NoRoute;
        }
        if any(&[
            "kex_exchange_identification",
            "Not allowed at this time",
            "banner exchange:",
        ]) {
            return Unreachable::TurnedAway;
        }
        Unreachable::Ssh {
            said: last_line(said).to_owned(),
        }
    }

    pub(crate) fn shows_nothing_ran(&self) -> bool {
        !matches!(self, Unreachable::Ssh { .. })
    }
}

pub(crate) fn last_line(said: &str) -> &str {
    said.lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("it said nothing")
}

#[cfg(test)]
mod tests {
    use super::Unreachable::{self, *};

    #[test]
    fn what_ssh_says_becomes_a_reason() {
        let said = [
            (
                "ssh: connect to host mini port 22: Connection refused\r\n",
                Refused,
            ),
            (
                "ssh: connect to host mini port 22: No route to host",
                NoRoute,
            ),
            ("ssh: connect to host mini port 22: Host is down", NoRoute),
            (
                "ssh: connect to host mini port 22: Network is unreachable",
                NoRoute,
            ),
            (
                "ssh: Could not resolve hostname mini: Name or service not known",
                NoRoute,
            ),
            (
                "ssh: connect to host mini port 22: Connection timed out",
                TimedOut,
            ),
            (
                "ssh: connect to host mini port 22: Operation timed out",
                TimedOut,
            ),
            ("Connection timed out during banner exchange", TimedOut),
            (
                "ant@mini: Permission denied (publickey,password).",
                NoKeyAccepted,
            ),
            (
                "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nHost key verification failed.",
                HostKeyChanged,
            ),
            (
                "No RSA host key is known for mini and you have requested strict checking.\nHost key verification failed.",
                HostKeyChanged,
            ),
            (
                "kex_exchange_identification: Connection closed by remote host",
                TurnedAway,
            ),
            (
                "kex_exchange_identification: Connection closed by remote host\nConnection closed by 127.0.0.1 port 22",
                TurnedAway,
            ),
            (
                "banner exchange: Connection to 127.0.0.1 port 22: Broken pipe",
                TurnedAway,
            ),
            (
                "Read from remote host mini: Connection timed out",
                Ssh {
                    said: "Read from remote host mini: Connection timed out".into(),
                },
            ),
            (
                "command-line: line 0: Bad configuration option: x\n\n",
                Ssh {
                    said: "command-line: line 0: Bad configuration option: x".into(),
                },
            ),
            (
                "",
                Ssh {
                    said: "it said nothing".into(),
                },
            ),
        ];
        for (text, reason) in said {
            assert_eq!(Unreachable::from_ssh(text), reason, "{text}");
        }
    }
}
