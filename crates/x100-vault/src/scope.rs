use x100_core::credential::{Credential, Refusal, Via};
use x100_core::id::{AgentId, ProjectId};
use x100_core::run::{Lease, RunPurpose};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Requester {
    pub project: ProjectId,
    pub agent: AgentId,
    pub lease: Lease,
    pub purpose: RunPurpose,
}

pub(crate) fn check(
    credential: &Credential,
    requester: &Requester,
    via: &Via,
) -> Result<(), Refusal> {
    if !credential.visible_to(requester.project) {
        return Err(Refusal::ProjectNotAllowed);
    }
    let scope = &credential.scope;
    match via {
        Via::Proxy { host } => {
            if scope.hosts.iter().any(|h| host_matches(h, host)) {
                Ok(())
            } else {
                Err(Refusal::HostNotAllowed)
            }
        }
        Via::Wrapper { command } => {
            if scope.commands.contains(command) {
                Ok(())
            } else {
                Err(Refusal::CommandNotAllowed)
            }
        }
    }
}

pub(crate) fn check_daemon(credential: &Credential, host: &str) -> Result<(), Refusal> {
    if credential.scope.hosts.iter().any(|h| host_matches(h, host)) {
        Ok(())
    } else {
        Err(Refusal::HostNotAllowed)
    }
}

fn host_matches(allowed: &str, host: &str) -> bool {
    allowed
        .trim_end_matches('.')
        .eq_ignore_ascii_case(host.trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use x100_core::credential::{CredentialScope, Projects};
    use x100_core::id::CredentialRef;

    use super::*;

    fn credential(projects: Projects) -> Credential {
        Credential {
            reference: CredentialRef::from_u128(1),
            name: "homebox".into(),
            scope: CredentialScope {
                hosts: BTreeSet::from(["api.homebox.test".to_owned()]),
                commands: BTreeSet::from(["homebox".to_owned()]),
                projects,
            },
            vault: x100_core::credential::VaultScope::Global,
        }
    }

    fn requester(purpose: RunPurpose) -> Requester {
        Requester {
            project: ProjectId::from_u128(7),
            agent: AgentId::from_u128(8),
            lease: Lease::first(x100_core::id::RunId::from_u128(9)),
            purpose,
        }
    }

    fn proxy(host: &str) -> Via {
        Via::Proxy { host: host.into() }
    }

    fn wrapper(command: &str) -> Via {
        Via::Wrapper {
            command: command.into(),
        }
    }

    #[test]
    fn each_dimension_is_checked() {
        let all = credential(Projects::All);
        let work = requester(RunPurpose::Work);
        assert_eq!(check(&all, &work, &proxy("api.homebox.test")), Ok(()));
        assert_eq!(check(&all, &work, &proxy("API.Homebox.test.")), Ok(()));
        assert_eq!(
            check(&all, &work, &proxy("evil.test")),
            Err(Refusal::HostNotAllowed)
        );
        assert_eq!(
            check(&all, &work, &proxy("sub.api.homebox.test")),
            Err(Refusal::HostNotAllowed)
        );
        assert_eq!(check(&all, &work, &wrapper("homebox")), Ok(()));
        assert_eq!(
            check(&all, &work, &wrapper("curl")),
            Err(Refusal::CommandNotAllowed)
        );
        let other = credential(Projects::Only(BTreeSet::from([ProjectId::from_u128(1)])));
        assert_eq!(
            check(&other, &work, &proxy("api.homebox.test")),
            Err(Refusal::ProjectNotAllowed)
        );
        let mine = credential(Projects::Only(BTreeSet::from([ProjectId::from_u128(7)])));
        assert_eq!(check(&mine, &work, &proxy("api.homebox.test")), Ok(()));
    }

    #[test]
    fn the_daemon_is_bound_by_the_hosts_alone() {
        let none = credential(Projects::Only(BTreeSet::new()));
        assert_eq!(check_daemon(&none, "API.homebox.test."), Ok(()));
        assert_eq!(
            check_daemon(&none, "evil.test"),
            Err(Refusal::HostNotAllowed)
        );
        assert_eq!(
            check(
                &none,
                &requester(RunPurpose::Work),
                &proxy("api.homebox.test")
            ),
            Err(Refusal::ProjectNotAllowed),
            "a credential with no project reaches no connection"
        );
    }
}
