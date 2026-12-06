use x100_client::ClientError;
use x100_core::id::ProjectId;
use x100_proto::{GitHubConnecting, GitHubMethod, HomeboxProject, Integration, IntegrationList};

use crate::app::{App, Then};
use crate::msg::Msg;
use crate::page::Setting;

#[derive(Debug, Default)]
pub struct Integrations {
    pub found: Option<Result<IntegrationList, String>>,
    pub projects: Option<Listed>,
    pub github_code: Option<(String, String)>,
}

#[derive(Debug)]
pub struct Listed {
    pub address: String,
    pub projects: Option<Result<Vec<HomeboxProject>, String>>,
}

#[derive(Debug, Clone)]
pub enum Asked {
    UseLocal,
    Address,
    Key { address: String },
    Disconnect(Integration),
}

pub enum Arrived {
    Found(Result<IntegrationList, ClientError>),
    Projects {
        address: String,
        result: Result<Vec<HomeboxProject>, ClientError>,
    },
    GitHubCode {
        code: String,
        at: String,
    },
}

impl App {
    pub(crate) fn look_around(&mut self) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let found = client.list_integrations().await;
            let _ = tx.send(Msg::Integration(Arrived::Found(found)));
        });
    }

    pub(crate) fn sync_homebox_projects(&mut self) {
        let connected = self.client.with_state(|s| {
            s.daemon
                .settings()
                .homebox
                .as_ref()
                .map(|c| c.address.clone())
        });
        let asked = self.integrations.projects.as_ref().map(|l| &l.address);
        if connected.as_ref() == asked {
            return;
        }
        self.integrations.projects = connected.clone().map(|address| Listed {
            address,
            projects: None,
        });
        let Some(address) = connected else {
            return;
        };
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client.homebox_projects().await.map(|p| p.projects);
            let _ = tx.send(Msg::Integration(Arrived::Projects { address, result }));
        });
    }

    pub(crate) fn integration_arrived(&mut self, arrived: Arrived) {
        let ig = &mut self.integrations;
        match arrived {
            Arrived::Found(found) => ig.found = Some(found.map_err(|e| e.to_string())),
            Arrived::Projects { address, result } => {
                if let Some(listed) = &mut ig.projects
                    && listed.address == address
                {
                    listed.projects = Some(result.map_err(|e| e.to_string()));
                }
            }
            Arrived::GitHubCode { code, at } => ig.github_code = Some((code, at)),
        }
    }

    pub(crate) fn integration_chosen(&mut self, project: ProjectId, s: Setting) {
        let client = self.client.clone();
        match s {
            Setting::HomeboxLocal => {
                let at = self
                    .integrations
                    .found
                    .as_ref()
                    .and_then(|f| f.as_ref().ok())
                    .and_then(|f| f.homebox.local.clone())
                    .unwrap_or_default();
                self.ask(
                    &format!(
                        "x100 will run one command in Homebox's container, homebox-admin, to make \
                         an edit key named x100 for {at}. The key goes straight to x100's vault. \
                         Go ahead? (y/n)"
                    ),
                    Then::Integration(Asked::UseLocal),
                );
            }
            Setting::HomeboxAddress => self.ask(
                "Homebox's address, such as https://homebox.example.com",
                Then::Integration(Asked::Address),
            ),
            Setting::Disconnect(which) => self.ask(
                &format!("Disconnect {}? (y/n)", name(which)),
                Then::Integration(Asked::Disconnect(which)),
            ),
            Setting::GitLab => self.spawn(async move {
                client.connect_gitlab().await?;
                Ok("Connected GitLab".into())
            }),
            Setting::GitHub(way) => {
                self.integrations.github_code = None;
                let tx = self.tx.clone();
                self.spawn(async move {
                    match client.connect_github(way).await? {
                        GitHubConnecting::Connected { account } => {
                            Ok(format!("Connected GitHub as {account}"))
                        }
                        GitHubConnecting::Approve {
                            user_code,
                            verification_uri,
                        } => {
                            let _ = tx.send(Msg::Integration(Arrived::GitHubCode {
                                code: user_code,
                                at: verification_uri,
                            }));
                            Ok(String::new())
                        }
                    }
                });
            }
            Setting::LinkHomebox(repo) => self.spawn(async move {
                let link = client.link_homebox(project, repo, None).await?;
                Ok(format!(
                    "Linked to {}, which deploys to {}",
                    link.project_name, link.environment
                ))
            }),
            Setting::UnlinkHomebox => self.spawn(async move {
                client.unlink_homebox(project).await?;
                Ok("Unlinked from Homebox".into())
            }),
            Setting::Deploy => {
                self.info("Deploying…");
                self.spawn(async move {
                    let done = client.deploy(project, None).await?;
                    Ok(match done.address {
                        Some(at) => format!("Deployed {} at {at}", short(&done.commit)),
                        None => format!("Deployed {}", short(&done.commit)),
                    })
                });
            }
            _ => {}
        }
    }

    pub(crate) fn integration_answered(&mut self, asked: Asked, text: String, yes: bool) {
        let client = self.client.clone();
        match asked {
            Asked::UseLocal if yes => self.spawn(async move {
                let c = client.connect_local_homebox().await?;
                Ok(format!("Connected Homebox at {}", c.connection.address))
            }),
            Asked::UseLocal => {}
            Asked::Address if text.is_empty() => {}
            Asked::Address => self.ask_secret(
                "API key made in Homebox (it is sent, never shown)",
                Then::Integration(Asked::Key { address: text }),
            ),
            Asked::Key { .. } if text.is_empty() => {
                self.fail("Give Homebox's address and an API key made there.")
            }
            Asked::Key { address } => self.spawn(async move {
                let c = client.connect_homebox_at(address, text).await?;
                Ok(format!("Connected Homebox at {}", c.connection.address))
            }),
            Asked::Disconnect(which) if yes => {
                if which == Integration::GitHub {
                    self.integrations.github_code = None;
                }
                let tx = self.tx.clone();
                self.spawn(async move {
                    client.disconnect_integration(which).await?;
                    let found = client.list_integrations().await;
                    let _ = tx.send(Msg::Integration(Arrived::Found(found)));
                    Ok(format!("Disconnected {}", name(which)))
                });
            }
            Asked::Disconnect(_) => {}
        }
    }
}

pub fn name(which: Integration) -> &'static str {
    match which {
        Integration::Homebox => "Homebox",
        Integration::GitHub => "GitHub",
        Integration::GitLab => "GitLab",
    }
}

pub fn method(way: GitHubMethod) -> &'static str {
    match way {
        GitHubMethod::LocalGh => "Use local gh",
        GitHubMethod::DeviceFlow => "Sign in with GitHub",
    }
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}
