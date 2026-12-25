use std::net::IpAddr;

use x100_core::action::{GitService, Risk, egress_line, leads_to, normal_host};
use x100_core::fold::ProjectState;

pub use x100_core::action::http_is_read as is_read;

use crate::gate::{Ruling, from_rule};
use crate::rule::{self, Matched, Rule};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Provider,
    RefusedByProxy,
    TelemetryDropped,
}

pub fn settled(how: Settled, host: &str, method: &str, path: &str) -> Ruling {
    let row = match how {
        Settled::Provider => &rule::EGRESS_PROVIDER,
        Settled::RefusedByProxy => &rule::EGRESS_REFUSED,
        Settled::TelemetryDropped => &rule::EGRESS_TELEMETRY,
    };
    let detail = egress_line(method, &normal_host(host), path);
    Ruling::Allow(from_rule(&Matched::because(row, detail)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    Matched(Matched),
    Unknown { floor: Risk },
}

enum Method {
    Read,
    Write,
    Only(&'static [&'static str]),
}

struct Row {
    hosts: &'static [&'static str],
    method: Method,
    rule: &'static Rule,
}

const REGISTRIES: &[&str] = &[
    "crates.io",
    "static.crates.io",
    "index.crates.io",
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "pypi.org",
    "files.pythonhosted.org",
    "rubygems.org",
    "proxy.golang.org",
    "repo.maven.apache.org",
    "repo1.maven.org",
    "hub.docker.com",
    "registry-1.docker.io",
    "ghcr.io",
];
const FORGES: &[&str] = &[
    "github.com",
    "api.github.com",
    "raw.githubusercontent.com",
    "codeload.github.com",
    "gitlab.com",
    "bitbucket.org",
];
const MESSAGING: &[&str] = &[
    "api.sendgrid.com",
    "api.mailgun.net",
    "api.postmarkapp.com",
    "api.resend.com",
    "api.twilio.com",
    "hooks.slack.com",
    "slack.com",
    "discord.com",
    "discordapp.com",
    "api.telegram.org",
];
const DEPLOY: &[&str] = &[
    "api.vercel.com",
    "api.netlify.com",
    "api.cloudflare.com",
    "api.fly.io",
    "api.machines.dev",
    "api.heroku.com",
    "api.render.com",
    "backboard.railway.app",
    "firebasehosting.googleapis.com",
];
const PAYMENT: &[&str] = &["api.stripe.com", "api.paddle.com", "api-m.paypal.com"];
const AUTH: &[&str] = &[
    "oauth2.googleapis.com",
    "login.microsoftonline.com",
    "sts.amazonaws.com",
    "iam.amazonaws.com",
];

const ROWS: &[Row] = &[
    Row {
        hosts: REGISTRIES,
        method: Method::Only(&["PUT", "PATCH", "DELETE"]),
        rule: &rule::EGRESS_PUBLISH,
    },
    Row {
        hosts: REGISTRIES,
        method: Method::Read,
        rule: &rule::EGRESS_REGISTRY_READ,
    },
    Row {
        hosts: REGISTRIES,
        method: Method::Write,
        rule: &rule::EGRESS_REGISTRY_WRITE,
    },
    Row {
        hosts: FORGES,
        method: Method::Only(&["DELETE"]),
        rule: &rule::EGRESS_FORGE_DELETE,
    },
    Row {
        hosts: FORGES,
        method: Method::Read,
        rule: &rule::EGRESS_FORGE_READ,
    },
    Row {
        hosts: FORGES,
        method: Method::Write,
        rule: &rule::EGRESS_FORGE_WRITE,
    },
    Row {
        hosts: MESSAGING,
        method: Method::Write,
        rule: &rule::EGRESS_MESSAGING_WRITE,
    },
    Row {
        hosts: MESSAGING,
        method: Method::Read,
        rule: &rule::EGRESS_MESSAGING_READ,
    },
    Row {
        hosts: DEPLOY,
        method: Method::Write,
        rule: &rule::EGRESS_DEPLOY_WRITE,
    },
    Row {
        hosts: DEPLOY,
        method: Method::Read,
        rule: &rule::EGRESS_DEPLOY_READ,
    },
    Row {
        hosts: PAYMENT,
        method: Method::Write,
        rule: &rule::EGRESS_PAYMENT_WRITE,
    },
    Row {
        hosts: PAYMENT,
        method: Method::Read,
        rule: &rule::EGRESS_PAYMENT_READ,
    },
    Row {
        hosts: AUTH,
        method: Method::Write,
        rule: &rule::EGRESS_AUTH_WRITE,
    },
];

fn is_host(host: &str, listed: &str) -> bool {
    host == listed
        || host
            .strip_suffix(listed)
            .is_some_and(|rest| rest.ends_with('.'))
}

pub fn read(
    state: &ProjectState,
    host: &str,
    method: &str,
    path: &str,
    git: Option<GitService>,
    private: &[IpAddr],
) -> Reading {
    let host = normal_host(host);
    let detail = egress_line(method, &host, path);
    if !state.private_approved(&host, private) {
        let detail = format!("{detail}{}", leads_to(&host, private));
        return Reading::Matched(Matched::because(&rule::EGRESS_PRIVATE, detail));
    }
    match git {
        Some(GitService::Push) => {
            return Reading::Matched(Matched::because(&rule::EGRESS_GIT_PUSH, detail));
        }
        Some(GitService::Fetch) => {
            return Reading::Matched(Matched::because(&rule::EGRESS_GIT_FETCH, detail));
        }
        Some(GitService::Unclear) => {
            return Reading::Matched(Matched::because(&rule::EGRESS_PATH_UNCLEAR, detail));
        }
        None => {}
    }
    let read = is_read(method);
    let hit = ROWS.iter().find(|row| {
        row.hosts.iter().any(|h| is_host(&host, h))
            && match row.method {
                Method::Read => read,
                Method::Write => !read,
                Method::Only(methods) => methods.iter().any(|m| method.eq_ignore_ascii_case(m)),
            }
    });
    if let Some(row) = hit {
        return Reading::Matched(Matched::because(row.rule, detail));
    }
    if state.host_approved(&host) {
        let rule = if read {
            &rule::EGRESS_SEEN_READ
        } else {
            &rule::EGRESS_SEEN_WRITE
        };
        return Reading::Matched(Matched::because(rule, detail));
    }
    Reading::Unknown {
        floor: if read { Risk::Low } else { Risk::Medium },
    }
}
