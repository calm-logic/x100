use std::num::NonZeroU16;
use std::path::PathBuf;

use x100_core::control::StopTarget;
use x100_core::id::{ActionId, DeviceId, ProjectId};
use x100_core::message::ChatTarget;

use crate::machines::{Address, EnvironmentsCmd, MachinesCmd};

pub const USAGE: &str = "\
usage: x100 [--socket PATH] [--daemon PATH] [--connect-timeout SECS] [COMMAND]

With no command, x100 opens the full screen. Its Tasks tab is the roadmap: Enter opens the
selected task's thread, c comments on it, Space or Left and Right fold a branch, f shows or
folds away finished work, S stops or starts it again. In a thread, r reviews a merge that waits
for you: c comments on the selected line, a approves, b sends it back, g runs a check that could
not run again, [ and ] turn the diff's pages. In Specs, Enter opens a spec file or the task that
links a heading, and Esc closes the file. Esc leaves a thread or a review. In Chat, Ctrl-N starts
a new conversation after the first message and Ctrl-L cycles through conversations.

commands:
  projects                         list projects: id, name, agents, live or idle
  new (--name NAME | --dir DIR | --github OWNER/REPO | --gitlab OWNER/REPO) [MESSAGE|-]      make a project, send MESSAGE to its project lead if given, print its id
  conversations [--project ID]     list conversations in creation order: primary or message id, title
  send [--project ID] [--conversation primary|new|ID] MESSAGE|-
                                   send to the project lead, answering the oldest question in
                                   that conversation (default primary). Prints the message id,
                                   also the conversation id for new
  chat [--project ID] [--conversation primary|ID] [-f] [--until TEXT] [--timeout SECS]
                                   print seq, who, text. Without a filter, includes all
                                   conversations and marks extra ones with [ID] before the text
  log [--project ID] [-n N | --all] [--raw | --housekeeping] [-f] [--until TEXT] [--timeout SECS]
                                   print the log, oldest first: seq, time, who, text;
                                   --raw prints every event, none folded or hidden
                                   --housekeeping includes routine bookkeeping
  actions [--project ID]           list the actions waiting for you
  integrations                     what is connected: homebox, address, primary domain; github, account
  gateway [status]                 whether paired phones can connect: state, address, port,
                                   advertised host, phones connected, certificate fingerprint
  gateway on --address IPV4 [--port PORT] [--advertise HOST]
                                   listen for phones on one address of this machine, port 8443
                                   unless set before. HOST is what phones are told to dial
  gateway off                      stop listening and end every phone's connection
  pair                             show a QR code and address that pair one phone, for 2 minutes
  devices                          list paired phones: id, name, paired at, connected
  devices revoke ID                unpair a phone, here and on every linked computer
  computers                        list the computers linked to this one: id, name, reachable,
                                   address, and why it cannot be reached
  computers link [CODE]            without a code, show one that links one computer, for 2
                                   minutes; run it with that code on the other computer. Both
                                   need the gateway on. Phones paired with one work with both,
                                   and their agents can write to each other
  computers unlink ID|NAME         end a link, on both computers
  approve ID [--project ID]        approve a held action
  deny ID [--project ID]           deny a held action
  release-window login DIR|harness ID WINDOW
                                   end a usage window's hold that x100 set wrongly: window,
                                   used, reset, the words it was held on
  tasks [--project ID]             list the project's tasks: id, status, stopped or not, title
  tasks throughput [--project ID] [--bucket day|hour] [--from TIME] [--to TIME] [--json]
                   [--under TASK] [--parent TASK] [--assignee NAME].. [--status S]..
                   [--level L].. [--priority P].. [--size N].. [--spec SPEC] [--query TEXT]
                                   tasks per UTC day or hour: start, opened, done, discarded,
                                   reflections closed, open at the end; then a total line with
                                   open at the start. TIME is 2026-12-01 or 2026-12-01T13:00,
                                   and --to covers the day or hour it names. Done counts a
                                   task at its first merge. The default is the project's
                                   whole life in days, every task. The filters are the Tasks
                                   view's, read at each bucket's end. --json prints the
                                   daemon's answer
  waiting                          what waits for you in every project: project, kind, since, what
  pause [--project ID]             pause the project: no turn starts until it is resumed
  resume [--project ID]            resume a paused project
  stop task|agent ID [--project ID]
                                   stop a task with its branch, or an agent with its tasks
  start-again task|agent ID [--project ID]
                                   start stopped work again
  stop-everything                  pause every project and end every connection now
  after-merge [--project ID]       the command run after x100 merges into main (not external merges), and its last run
  after-merge set [--project ID] [--host] [--network] [--timeout SECS] [--quiet SECS] COMMAND
                                   set it: run in a sandbox unless --host, which runs it on this
                                   machine as you and asks you first, on a terminal
  after-merge clear [--project ID] clear it
  after-merge run [--project ID]   run it now on main as it is; print the commit
  pipeline [--project ID]          the release stages in order, the after-merge command first
  pipeline add [--project ID] [--yes] NAME ENVIRONMENT COMMAND
                                   append a stage: ENVIRONMENT is development, staging or
                                   production; --yes asks your yes before it runs
  pipeline clear [--project ID]    clear the stages after the after-merge command
  machines                         list machines: name, address, health, risk floor, host key
                                   fingerprint, id
  machines scan HOST [--user USER] [--port PORT]
                                   print the host keys a machine offers; trusts nothing
  machines add NAME HOST --fingerprint SHA256:... [--user USER] [--port PORT] [--floor RISK]
                                   add a machine reached with your own SSH keys, once you have
                                   compared its fingerprint with the machine's own. Every
                                   command there is rated at least RISK, medium unless given
  machines confirm NAME --fingerprint SHA256:...
                                   confirm a machine's new host key after it changed
  machines probe NAME              connect to it now and print what was found
  machines floor NAME low|medium|high
                                   set the least risk its commands are rated at
  machines remove NAME             remove it and forget its host key
  environments [--project ID]      list the project's environments: name, purpose, place, id
  environments add NAME --machine MACHINE --purpose PURPOSE [--workdir DIR] [--project ID]
                                   let the project's agents run commands on a machine, as your
                                   account there. They start in DIR, absolute or from that
                                   account's home, and it does not contain them. PURPOSE is
                                   compute, preview, development, staging or production, and
                                   production always asks you first
  environments remove NAME [--project ID]
                                   take that away
  skills [--project ID] [--scope library|project] [--json]
                                   list skills: name, origin, version, revision, shadows, description
  skills read NAME [--project ID] [--scope library|project] [--json]
                                   print a skill's SKILL.md, or JSON with --json
  skills write NAME --scope library|project [--project ID] [--base REV] [--] TEXT|-
                                   write a skill, print version and commit id

Output is one record per line, fields separated by a tab. The project defaults to $X100_PROJECT,
then the one last open in the full screen, then the only one.

exit codes: 0 done, 1 refused or failed, 2 wrong usage, 3 no daemon answered, 4 timed out,
5 the daemon is another build
";

#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub socket: Option<PathBuf>,
    pub daemon: Option<PathBuf>,
    pub connect_timeout: Option<u64>,
    pub command: Option<Command>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Projects,
    New {
        source: x100_proto::ProjectSource,
        message: Option<String>,
    },
    Conversations {
        project: Option<ProjectId>,
    },
    Send {
        project: Option<ProjectId>,
        target: ChatTarget,
        message: String,
    },
    Chat {
        project: Option<ProjectId>,
        target: Option<ChatTarget>,
        follow: Follow,
    },
    Log {
        project: Option<ProjectId>,
        last: Option<usize>,
        raw: bool,
        housekeeping: bool,
        follow: Follow,
    },
    Actions {
        project: Option<ProjectId>,
    },
    Integrations,
    Gateway(GatewayCmd),
    Pair,
    Devices,
    RevokeDevice(DeviceId),
    Computers(ComputersCmd),
    ReleaseWindow {
        account: x100_core::capacity::Account,
        window: String,
    },
    Decide {
        project: Option<ProjectId>,
        action: ActionId,
        approve: bool,
    },
    Tasks {
        project: Option<ProjectId>,
    },
    TasksThroughput {
        project: Option<ProjectId>,
        range: x100_core::task_history::throughput::Range,
        filter: Box<x100_core::task_search::TaskFilter>,
        json: bool,
    },
    Waiting,
    Pause {
        project: Option<ProjectId>,
        pause: bool,
    },
    Stop {
        project: Option<ProjectId>,
        target: StopTarget,
        again: bool,
    },
    StopEverything,
    AfterMerge {
        project: Option<ProjectId>,
        what: AfterMergeCmd,
    },
    Pipeline {
        project: Option<ProjectId>,
        what: PipelineCmd,
    },
    Machines(MachinesCmd),
    Environments {
        project: Option<ProjectId>,
        what: EnvironmentsCmd,
    },
    Skills {
        project: Option<ProjectId>,
        scope: Option<x100_core::skill::SkillScope>,
        what: SkillsCmd,
        json: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum ComputersCmd {
    List,
    Invite,
    Link(String),
    Unlink(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum GatewayCmd {
    Status,
    On {
        address: String,
        port: Option<NonZeroU16>,
        advertise: Option<String>,
    },
    Off,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SkillsCmd {
    List,
    Read {
        name: x100_core::skill::SkillName,
    },
    Write {
        name: x100_core::skill::SkillName,
        text: String,
        base_revision: Option<x100_core::git::CommitId>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum AfterMergeCmd {
    Show,
    Set(x100_core::after_merge::AfterMerge),
    Clear,
    Run,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PipelineCmd {
    Show,
    Add(x100_core::pipeline::Stage),
    Clear,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Follow {
    pub follow: bool,
    pub until: Option<String>,
    pub timeout_secs: Option<u64>,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut it = args.into_iter().peekable();
    let mut socket = None;
    let mut daemon = None;
    let mut connect_timeout = None;
    let mut name = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--socket" => socket = Some(PathBuf::from(it.next().ok_or("--socket needs a path")?)),
            "--daemon" => daemon = Some(PathBuf::from(it.next().ok_or("--daemon needs a path")?)),
            "--connect-timeout" => {
                let v = it.next().ok_or("--connect-timeout needs seconds")?;
                connect_timeout = Some(v.parse().map_err(|_| format!("{v} is not a number"))?);
            }
            "-h" | "--help" | "help" => {
                return Ok(Args {
                    socket,
                    daemon,
                    connect_timeout,
                    command: Some(Command::Help),
                });
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(format!("unknown option {other}"));
            }
            other => {
                name = Some(other.to_owned());
                break;
            }
        }
    }
    let Some(name) = name else {
        return Ok(Args {
            socket,
            daemon,
            connect_timeout,
            command: None,
        });
    };
    let rest: Vec<String> = it.collect();
    let command = command(&name, rest)?;
    Ok(Args {
        socket,
        daemon,
        connect_timeout,
        command: Some(command),
    })
}

struct Flags {
    conversation: Option<ChatTarget>,
    project: Option<ProjectId>,
    source: Option<x100_proto::ProjectSource>,
    last: Option<usize>,
    all: bool,
    raw: bool,
    housekeeping: bool,
    follow: Follow,
    host: bool,
    network: bool,
    yes: bool,
    quiet: Option<u64>,
    bucket: Option<x100_core::task_history::throughput::Bucket>,
    from: Option<x100_core::time::Timestamp>,
    to: Option<x100_core::time::Timestamp>,
    json: bool,
    scope: Option<x100_core::skill::SkillScope>,
    base: Option<x100_core::git::CommitId>,
    filter: x100_core::task_search::TaskFilter,
    user: Option<x100_core::machine::SshUser>,
    port: Option<NonZeroU16>,
    address: Option<String>,
    advertise: Option<String>,
    fingerprint: Option<String>,
    floor: Option<x100_core::action::Risk>,
    machine: Option<String>,
    workdir: Option<String>,
    purpose: Option<x100_core::environment::EnvironmentPurpose>,
    positional: Vec<String>,
}

macro_rules! named {
    ($v:expr) => {{
        let v: String = $v;
        serde_json::from_value(serde_json::Value::String(v.clone()))
            .map_err(|e| format!("{v}: {e}"))
    }};
}

fn flags(rest: Vec<String>) -> Result<Flags, String> {
    let mut f = Flags {
        conversation: None,
        project: None,
        source: None,
        last: None,
        all: false,
        raw: false,
        housekeeping: false,
        follow: Follow::default(),
        host: false,
        network: false,
        yes: false,
        quiet: None,
        bucket: None,
        from: None,
        to: None,
        json: false,
        scope: None,
        base: None,
        filter: Default::default(),
        user: None,
        port: None,
        address: None,
        advertise: None,
        fingerprint: None,
        floor: None,
        machine: None,
        workdir: None,
        purpose: None,
        positional: Vec::new(),
    };
    let mut it = rest.into_iter();
    while let Some(a) = it.next() {
        let mut value = |what: &str| it.next().ok_or_else(|| format!("{a} needs {what}"));
        match a.as_str() {
            "--conversation" => {
                if f.conversation.is_some() {
                    return Err("choose only one conversation".into());
                }
                let v = value("primary, new or a conversation id")?;
                f.conversation = Some(match v.as_str() {
                    "primary" => ChatTarget::Primary,
                    "new" => ChatTarget::New,
                    _ => ChatTarget::Thread(v.parse().map_err(|e| format!("{v}: {e}"))?),
                });
            }
            "--project" | "-p" => {
                let v = value("a project id")?;
                f.project = Some(v.parse().map_err(|e| format!("{v}: {e}"))?);
            }
            "--name" | "--dir" | "--github" | "--gitlab" => {
                use x100_proto::{ProjectSource, RepositoryProvider};
                if f.source.is_some() {
                    return Err("Choose only one project source".into());
                }
                let input = value("a project source")?;
                f.source = Some(match a.as_str() {
                    "--name" => ProjectSource::New { name: input },
                    "--dir" => ProjectSource::Local {
                        path: input,
                        name: None,
                    },
                    _ => {
                        let (owner, repo) = input
                            .rsplit_once('/')
                            .ok_or("Give a repository as owner/repo")?;
                        let provider = if a == "--github" {
                            RepositoryProvider::GitHub
                        } else {
                            RepositoryProvider::GitLab
                        };
                        ProjectSource::Repository {
                            provider,
                            owner: owner.into(),
                            repo: repo.into(),
                        }
                    }
                });
            }
            "-n" => {
                let v = value("a number")?;
                f.last = Some(v.parse().map_err(|_| format!("{v} is not a number"))?);
            }
            "--all" => f.all = true,
            "--raw" => f.raw = true,
            "--housekeeping" => f.housekeeping = true,
            "--host" => f.host = true,
            "--network" => f.network = true,
            "--yes" => f.yes = true,
            "--quiet" => {
                let v = value("seconds")?;
                f.quiet = Some(v.parse().map_err(|_| format!("{v} is not a number"))?);
            }
            "--bucket" => f.bucket = Some(value("hour or day")?.parse()?),
            "--from" | "--to" => {
                use x100_core::task_history::throughput::{Edge, parse_time};
                let v = value("a time, as 2026-12-01 or 2026-12-01T13:00")?;
                if a == "--from" {
                    f.from = Some(parse_time(&v, Edge::From)?);
                } else {
                    f.to = Some(parse_time(&v, Edge::To)?);
                }
            }
            "--json" => f.json = true,
            "--user" => f.user = Some(value("a user name")?.parse().map_err(text)?),
            "--port" => {
                let v = value("a port")?;
                f.port = Some(v.parse().map_err(|_| format!("{v} is not a port"))?);
            }
            "--address" => f.address = Some(value("an IPv4 address")?),
            "--advertise" => f.advertise = Some(value("a host name or address")?),
            "--fingerprint" => f.fingerprint = Some(value("a fingerprint, as SHA256:...")?),
            "--floor" => f.floor = Some(named!(value("low, medium or high")?)?),
            "--machine" => f.machine = Some(value("a machine's name")?),
            "--workdir" => f.workdir = Some(value("a directory on the machine")?),
            "--purpose" => {
                f.purpose = Some(named!(value(
                    "compute, preview, development, staging or production"
                )?)?)
            }
            "--scope" => {
                let v = value("library or project")?;
                f.scope = Some(match v.as_str() {
                    "library" => x100_core::skill::SkillScope::Library,
                    "project" => x100_core::skill::SkillScope::Project,
                    other => return Err(format!("--scope takes library or project, not {other}")),
                });
            }
            "--base" | "--base-revision" => {
                let v = value("a commit id")?;
                f.base = Some(x100_core::git::CommitId(v));
            }
            "--under" => f.filter.under = Some(value("a task, as T-004 or its id")?),
            "--parent" => f.filter.parent = Some(value("a task, as T-004 or its id")?),
            "--assignee" => f.filter.assignee.push(value("an agent's role or id")?),
            "--spec" => f.filter.spec = Some(value("a spec, as PRD-105 or its id")?),
            "--query" => f.filter.query = Some(value("words")?),
            "--status" => f.filter.status.push(named!(value("a status")?)?),
            "--level" => f.filter.level.push(named!(value("epic, story or task")?)?),
            "--priority" => f
                .filter
                .priority
                .push(named!(value("later, normal or urgent")?)?),
            "--size" => {
                let v = value("a size, 1 to 5")?;
                let n: u8 = v.parse().map_err(|_| format!("{v}: a size is 1 to 5"))?;
                f.filter
                    .size
                    .push(n.try_into().map_err(|e| format!("{v}: {e}"))?);
            }
            "-f" | "--follow" => f.follow.follow = true,
            "--until" => f.follow.until = Some(value("text")?),
            "--timeout" => {
                let v = value("seconds")?;
                f.follow.timeout_secs =
                    Some(v.parse().map_err(|_| format!("{v} is not a number"))?);
            }
            "--" => {
                f.positional.extend(it);
                break;
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(format!("unknown option {other}"));
            }
            _ => f.positional.push(a),
        }
    }
    Ok(f)
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn gateway(f: Flags) -> Result<GatewayCmd, String> {
    let words: Vec<&str> = f.positional.iter().map(String::as_str).collect();
    Ok(match words.as_slice() {
        [] | ["status"] => GatewayCmd::Status,
        ["off"] => GatewayCmd::Off,
        ["on"] => GatewayCmd::On {
            address: f.address.ok_or("gateway on needs --address IPV4")?,
            port: f.port,
            advertise: f.advertise,
        },
        _ => return Err("gateway takes status, on or off".into()),
    })
}

fn machines(f: Flags) -> Result<MachinesCmd, String> {
    use x100_core::action::Risk;
    let address = |host: &str| {
        Ok::<_, String>(Address {
            host: host.parse().map_err(text)?,
            user: f.user.clone(),
            port: f.port,
        })
    };
    let words: Vec<&str> = f.positional.iter().map(String::as_str).collect();
    Ok(match words.as_slice() {
        [] => MachinesCmd::List,
        ["scan", host] => MachinesCmd::Scan(address(host)?),
        ["add", name, host] => MachinesCmd::Add {
            name: (*name).to_owned(),
            address: address(host)?,
            fingerprint: f.fingerprint.clone(),
            floor: f.floor.unwrap_or(Risk::Medium),
        },
        ["confirm", name] => MachinesCmd::Confirm {
            name: (*name).to_owned(),
            fingerprint: f.fingerprint.clone(),
        },
        ["probe", name] => MachinesCmd::Probe {
            name: (*name).to_owned(),
        },
        ["floor", name, floor] => MachinesCmd::Floor {
            name: (*name).to_owned(),
            floor: named!((*floor).to_owned())?,
        },
        ["remove", name] => MachinesCmd::Remove {
            name: (*name).to_owned(),
        },
        _ => {
            return Err(
                "machines takes nothing, scan HOST, add NAME HOST, confirm NAME, \
                        probe NAME, floor NAME low|medium|high or remove NAME"
                    .into(),
            );
        }
    })
}

fn environments(f: Flags) -> Result<EnvironmentsCmd, String> {
    let words: Vec<&str> = f.positional.iter().map(String::as_str).collect();
    Ok(match words.as_slice() {
        [] => EnvironmentsCmd::List,
        ["add", name] => EnvironmentsCmd::Add {
            name: (*name).to_owned(),
            machine: f.machine.ok_or("environments add needs --machine NAME")?,
            workdir: f.workdir,
            purpose: f
                .purpose
                .ok_or("environments add needs --purpose, such as development")?,
        },
        ["remove", name] => EnvironmentsCmd::Remove {
            name: (*name).to_owned(),
        },
        _ => return Err("environments takes nothing, add NAME or remove NAME".into()),
    })
}

fn command(name: &str, rest: Vec<String>) -> Result<Command, String> {
    let mut f = flags(rest)?;
    if f.conversation.is_some() && !matches!(name, "send" | "chat") {
        return Err("--conversation is for send and chat".into());
    }
    if name == "chat" && f.conversation == Some(ChatTarget::New) {
        return Err("start a conversation with send --conversation new".into());
    }
    let no_more = |f: &Flags| {
        if f.positional.is_empty() {
            Ok(())
        } else {
            Err("too many arguments".to_owned())
        }
    };
    Ok(match name {
        "projects" => {
            no_more(&f)?;
            Command::Projects
        }
        "new" => {
            if f.positional.len() > 1 {
                return Err("new takes one message; quote it".into());
            }
            Command::New {
                source: f
                    .source
                    .ok_or("Choose --name, --dir, --github or --gitlab")?,
                message: f.positional.pop(),
            }
        }
        "conversations" => {
            no_more(&f)?;
            Command::Conversations { project: f.project }
        }
        "send" => {
            if f.positional.len() != 1 {
                return Err(
                    "send takes one message; quote it, or give - to read it from stdin".into(),
                );
            }
            Command::Send {
                project: f.project,
                target: f.conversation.unwrap_or_default(),
                message: f.positional.remove(0),
            }
        }
        "chat" => {
            no_more(&f)?;
            Command::Chat {
                project: f.project,
                target: f.conversation,
                follow: f.follow,
            }
        }
        "log" => {
            no_more(&f)?;
            let last = if f.all {
                None
            } else {
                Some(f.last.unwrap_or(50))
            };
            Command::Log {
                project: f.project,
                last,
                raw: f.raw,
                housekeeping: f.housekeeping,
                follow: f.follow,
            }
        }
        "actions" => {
            no_more(&f)?;
            Command::Actions { project: f.project }
        }
        "integrations" => {
            no_more(&f)?;
            Command::Integrations
        }
        "gateway" => Command::Gateway(gateway(f)?),
        "pair" => {
            no_more(&f)?;
            Command::Pair
        }
        "devices" => match f.positional.as_slice() {
            [] => Command::Devices,
            [verb, id] if verb == "revoke" => {
                Command::RevokeDevice(id.parse().map_err(|e| format!("{id}: {e}"))?)
            }
            _ => return Err("devices takes nothing, or revoke and one device id".into()),
        },
        "computers" => Command::Computers(match f.positional.as_slice() {
            [] => ComputersCmd::List,
            [verb] if verb == "link" => ComputersCmd::Invite,
            [verb, code] if verb == "link" => ComputersCmd::Link(code.clone()),
            [verb, which] if verb == "unlink" => ComputersCmd::Unlink(which.clone()),
            _ => return Err("computers takes nothing, link [CODE], or unlink ID|NAME".into()),
        }),
        "release-window" => {
            let [kind, id, window] = f.positional.as_slice() else {
                return Err("release-window takes login DIR or harness ID, then the window".into());
            };
            let account = match kind.as_str() {
                "login" => {
                    x100_core::capacity::Account::Login(x100_core::harness::Login(id.clone()))
                }
                "harness" => x100_core::capacity::Account::Harness(
                    id.parse().map_err(|e| format!("{id}: {e}"))?,
                ),
                other => return Err(format!("{other}: say login or harness")),
            };
            Command::ReleaseWindow {
                account,
                window: window.clone(),
            }
        }
        "approve" | "deny" => {
            if f.positional.len() != 1 {
                return Err(format!("{name} takes one action id"));
            }
            let id = f.positional.remove(0);
            let action = id.parse().map_err(|e| format!("{id}: {e}"))?;
            Command::Decide {
                project: f.project,
                action,
                approve: name == "approve",
            }
        }
        "tasks" if f.positional.first().is_some_and(|p| p == "throughput") => {
            f.positional.remove(0);
            no_more(&f)?;
            Command::TasksThroughput {
                project: f.project,
                range: x100_core::task_history::throughput::Range {
                    bucket: f.bucket.unwrap_or_default(),
                    from: f.from,
                    to: f.to,
                },
                filter: Box::new(f.filter),
                json: f.json,
            }
        }
        "tasks" => {
            if let Some(what) = f.positional.first() {
                return Err(format!("tasks takes throughput or nothing, not {what}"));
            }
            Command::Tasks { project: f.project }
        }
        "waiting" => {
            no_more(&f)?;
            Command::Waiting
        }
        "pause" | "resume" => {
            no_more(&f)?;
            Command::Pause {
                project: f.project,
                pause: name == "pause",
            }
        }
        "stop" | "start-again" => {
            let [what, id] = f.positional.as_slice() else {
                return Err(format!("{name} takes task ID or agent ID"));
            };
            let target = match what.as_str() {
                "task" => StopTarget::Task(id.parse().map_err(|e| format!("{id}: {e}"))?),
                "agent" => StopTarget::Agent(id.parse().map_err(|e| format!("{id}: {e}"))?),
                other => return Err(format!("{name} stops a task or an agent, not {other}")),
            };
            Command::Stop {
                project: f.project,
                target,
                again: name == "start-again",
            }
        }
        "stop-everything" => {
            no_more(&f)?;
            Command::StopEverything
        }
        "after-merge" => {
            let what = match f.positional.first().map(String::as_str) {
                None => AfterMergeCmd::Show,
                Some("clear") if f.positional.len() == 1 => AfterMergeCmd::Clear,
                Some("run") if f.positional.len() == 1 => AfterMergeCmd::Run,
                Some("set") => {
                    let [_, command] = f.positional.as_slice() else {
                        return Err("after-merge set takes one command; quote it".into());
                    };
                    let mut a = x100_core::after_merge::AfterMerge::new(command.clone());
                    a.on_host = f.host;
                    a.network = f.network;
                    if let Some(secs) = f.follow.timeout_secs {
                        a.timeout = std::time::Duration::from_secs(secs);
                    }
                    if let Some(secs) = f.quiet {
                        a.quiet_for = std::time::Duration::from_secs(secs);
                    }
                    AfterMergeCmd::Set(a)
                }
                Some(other) => {
                    return Err(format!(
                        "after-merge takes set COMMAND, clear or run, not {other}"
                    ));
                }
            };
            Command::AfterMerge {
                project: f.project,
                what,
            }
        }
        "pipeline" => {
            let what = match f.positional.as_slice() {
                [] => PipelineCmd::Show,
                [verb] if verb == "clear" => PipelineCmd::Clear,
                [verb, name, env, command] if verb == "add" => {
                    let environment = x100_core::pipeline::StageEnvironment::named(env)
                        .ok_or_else(|| {
                            format!(
                                "pipeline add takes development, staging or production, not {env}"
                            )
                        })?;
                    PipelineCmd::Add(x100_core::pipeline::Stage {
                        name: name.clone(),
                        command: command.clone(),
                        environment,
                        needs_yes: f.yes,
                    })
                }
                _ => {
                    return Err(
                        "pipeline takes add NAME ENVIRONMENT COMMAND, clear, or nothing; quote the command"
                            .into(),
                    );
                }
            };
            Command::Pipeline {
                project: f.project,
                what,
            }
        }
        "machines" => Command::Machines(machines(f)?),
        "environments" => Command::Environments {
            project: f.project,
            what: environments(f)?,
        },
        "skills" => {
            let what = match f.positional.first().map(String::as_str) {
                None => SkillsCmd::List,
                Some("read") => {
                    let [_, skill] = f.positional.as_slice() else {
                        return Err("skills read takes one skill name".into());
                    };
                    SkillsCmd::Read {
                        name: x100_core::skill::SkillName(skill.clone()),
                    }
                }
                Some("write") => {
                    if f.scope.is_none() {
                        return Err("skills write requires --scope library|project".into());
                    }
                    let [_, skill, text] = f.positional.as_slice() else {
                        return Err("skills write takes NAME and TEXT (or - for stdin)".into());
                    };
                    SkillsCmd::Write {
                        name: x100_core::skill::SkillName(skill.clone()),
                        text: text.clone(),
                        base_revision: f.base,
                    }
                }
                Some(other) => {
                    return Err(format!("skills takes read or write, not {other}"));
                }
            };
            Command::Skills {
                project: f.project,
                scope: f.scope,
                what,
                json: f.json,
            }
        }
        other => return Err(format!("no command {other}; try x100 help")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Args, String> {
        parse(args.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn no_command_is_the_full_screen() {
        assert_eq!(p(&[]).unwrap().command, None);
        assert_eq!(p(&["--socket", "/s"]).unwrap().socket, Some("/s".into()));
    }

    #[test]
    fn conversation_flags_reject_ambiguous_or_unrelated_destinations() {
        assert!(p(&["chat", "--conversation", "new"]).is_err());
        assert!(p(&["tasks", "--conversation", "primary"]).is_err());
        assert!(
            p(&[
                "send",
                "--conversation",
                "new",
                "--conversation",
                "primary",
                "hello"
            ])
            .is_err()
        );
        assert!(p(&["send", "--conversation", "unknown", "hello"]).is_err());
    }

    #[test]
    fn log_defaults_and_follow() {
        let Command::Log { last, follow, .. } = p(&["log", "-f", "--until", "done"])
            .unwrap()
            .command
            .unwrap()
        else {
            panic!("a log command");
        };
        assert_eq!(last, Some(50));
        assert!(follow.follow);
        assert_eq!(follow.until.as_deref(), Some("done"));
    }

    #[test]
    fn stop_names_a_task_or_an_agent() {
        let task = "tsk_01M74XE8PG0000000000000011";
        let Command::Stop { target, again, .. } =
            p(&["stop", "task", task]).unwrap().command.unwrap()
        else {
            panic!("a stop");
        };
        assert_eq!(target, StopTarget::Task(task.parse().unwrap()));
        assert!(!again);
        assert!(p(&["stop", "job", task]).unwrap_err().contains("not job"));
        assert!(
            p(&["start-again", "task"])
                .unwrap_err()
                .contains("task ID or agent ID")
        );
    }

    #[test]
    fn after_merge_sets_clears_and_runs() {
        let Command::AfterMerge {
            what: AfterMergeCmd::Set(a),
            ..
        } = p(&[
            "after-merge",
            "set",
            "--host",
            "--timeout",
            "7200",
            "--quiet",
            "60",
            "scripts/install.sh",
        ])
        .unwrap()
        .command
        .unwrap()
        else {
            panic!("a set");
        };
        assert_eq!(a.command, "scripts/install.sh");
        assert!(a.on_host);
        assert_eq!(a.timeout, std::time::Duration::from_secs(7200));
        assert_eq!(a.quiet_for, std::time::Duration::from_secs(60));
        let run = p(&["after-merge", "run"]).unwrap().command.unwrap();
        assert!(matches!(
            run,
            Command::AfterMerge {
                what: AfterMergeCmd::Run,
                ..
            }
        ));
        assert!(
            p(&["after-merge", "set"])
                .unwrap_err()
                .contains("one command")
        );
        assert!(p(&["after-merge", "go"]).unwrap_err().contains("not go"));
    }

    #[test]
    fn pipeline_adds_stages_by_environment_and_clears_them() {
        let Command::Pipeline {
            what: PipelineCmd::Add(stage),
            ..
        } = p(&[
            "pipeline",
            "add",
            "--yes",
            "ship",
            "production",
            "make ship",
        ])
        .unwrap()
        .command
        .unwrap()
        else {
            panic!("an add");
        };
        assert_eq!(stage.name, "ship");
        assert_eq!(stage.command, "make ship");
        assert_eq!(
            stage.environment,
            x100_core::pipeline::StageEnvironment::Production
        );
        assert!(stage.needs_yes);
        assert!(matches!(
            p(&["pipeline"]).unwrap().command,
            Some(Command::Pipeline {
                what: PipelineCmd::Show,
                ..
            })
        ));
        assert!(matches!(
            p(&["pipeline", "clear"]).unwrap().command,
            Some(Command::Pipeline {
                what: PipelineCmd::Clear,
                ..
            })
        ));
        assert!(
            p(&["pipeline", "add", "ship", "preview", "make"])
                .unwrap_err()
                .contains("not preview")
        );
        assert!(p(&["pipeline", "add", "ship"]).is_err());
    }

    #[test]
    fn tasks_throughput_takes_a_bucket_a_range_in_utc_and_the_filter() {
        let Command::TasksThroughput { range, json, .. } = p(&[
            "tasks",
            "throughput",
            "--bucket",
            "hour",
            "--from",
            "2026-12-01T13:00",
            "--to",
            "2026-12-01",
            "--json",
        ])
        .unwrap()
        .command
        .unwrap() else {
            panic!("tasks throughput");
        };
        assert_eq!(
            range.bucket,
            x100_core::task_history::throughput::Bucket::Hour
        );
        let ms = |t: Option<x100_core::time::Timestamp>| t.map(|t| t.as_millis());
        assert_eq!(ms(range.from), Some(1_796_083_200_000 + 13 * 3_600_000));
        assert_eq!(ms(range.to), Some(1_796_083_200_000 + 24 * 3_600_000));
        assert!(json);
        let Command::TasksThroughput {
            range,
            filter,
            json,
            ..
        } = p(&["tasks", "throughput"]).unwrap().command.unwrap()
        else {
            panic!("tasks throughput");
        };
        assert_eq!(range, x100_core::task_history::throughput::Range::default());
        assert!(filter.is_empty());
        assert!(!json);
        let Command::TasksThroughput { filter, .. } = p(&[
            "tasks",
            "throughput",
            "--under",
            "T-004",
            "--assignee",
            "Tech",
            "--assignee",
            "UI",
            "--status",
            "in_review",
            "--level",
            "story",
            "--priority",
            "urgent",
            "--size",
            "3",
        ])
        .unwrap()
        .command
        .unwrap() else {
            panic!("tasks throughput");
        };
        use x100_core::task_search::{TaskFilter, TaskStatus};
        assert_eq!(
            *filter,
            TaskFilter {
                under: Some("T-004".into()),
                assignee: vec!["Tech".into(), "UI".into()],
                status: vec![TaskStatus::InReview],
                level: vec![x100_core::task::Level::Story],
                priority: vec![x100_core::capacity::Priority::Urgent],
                size: vec![x100_core::size::Size::new(3).unwrap()],
                ..TaskFilter::default()
            }
        );
        assert!(
            p(&["tasks", "throughput", "--status", "finished"])
                .unwrap_err()
                .contains("finished")
        );
        assert!(
            p(&["tasks", "throughput", "--size", "6"])
                .unwrap_err()
                .contains("6")
        );
        assert!(
            p(&["tasks", "throughput", "--bucket", "week"])
                .unwrap_err()
                .contains("hour or day")
        );
        assert!(
            p(&["tasks", "throughput", "--from", "2026-12-01T13:30"])
                .unwrap_err()
                .contains("minutes must be 00")
        );
        assert!(p(&["tasks", "later"]).unwrap_err().contains("not later"));
    }

    #[test]
    fn the_gateway_and_its_phones_are_managed() {
        let command = |args: &[&str]| {
            parse(args.iter().map(|a| a.to_string())).map(|parsed| parsed.command.unwrap())
        };
        assert_eq!(
            command(&["gateway"]),
            Ok(Command::Gateway(GatewayCmd::Status))
        );
        assert_eq!(
            command(&["gateway", "status"]),
            Ok(Command::Gateway(GatewayCmd::Status))
        );
        assert_eq!(
            command(&["gateway", "off"]),
            Ok(Command::Gateway(GatewayCmd::Off))
        );
        assert_eq!(
            command(&["gateway", "on", "--address", "192.168.1.5"]),
            Ok(Command::Gateway(GatewayCmd::On {
                address: "192.168.1.5".into(),
                port: None,
                advertise: None,
            }))
        );
        assert_eq!(
            command(&[
                "gateway",
                "on",
                "--address",
                "127.0.0.1",
                "--port",
                "65535",
                "--advertise",
                "box.local",
            ]),
            Ok(Command::Gateway(GatewayCmd::On {
                address: "127.0.0.1".into(),
                port: NonZeroU16::new(65535),
                advertise: Some("box.local".into()),
            }))
        );
        for port in ["0", "65536", "http"] {
            let on = ["gateway", "on", "--address", "127.0.0.1", "--port", port];
            assert!(command(&on).is_err(), "{port}");
        }
        assert!(command(&["gateway", "on"]).is_err());
        assert!(command(&["gateway", "restart"]).is_err());
        assert_eq!(command(&["pair"]), Ok(Command::Pair));
        assert!(command(&["pair", "phone"]).is_err());
        assert_eq!(command(&["devices"]), Ok(Command::Devices));
        let device = DeviceId::from_u128(7);
        assert_eq!(
            command(&["devices", "revoke", &device.to_string()]),
            Ok(Command::RevokeDevice(device))
        );
        assert!(command(&["devices", "revoke"]).is_err());
        assert!(command(&["devices", "revoke", "tsk_1"]).is_err());
        for (args, expected) in [
            (&["computers"][..], ComputersCmd::List),
            (&["computers", "link"], ComputersCmd::Invite),
            (
                &["computers", "link", "x100://link?a=b"],
                ComputersCmd::Link("x100://link?a=b".into()),
            ),
            (
                &["computers", "unlink", "mac"],
                ComputersCmd::Unlink("mac".into()),
            ),
        ] {
            assert_eq!(command(args), Ok(Command::Computers(expected)));
        }
        assert!(command(&["computers", "unlink"]).is_err());
        assert!(command(&["computers", "mac"]).is_err());
    }

    #[test]
    fn machines_are_scanned_added_with_a_fingerprint_and_granted() {
        let parsed = |args: &[&str]| p(args).unwrap().command.unwrap();
        let address = Address {
            host: "mini.local".parse().unwrap(),
            user: Some("ant".parse().unwrap()),
            port: std::num::NonZeroU16::new(2222),
        };
        assert_eq!(
            parsed(&[
                "machines",
                "add",
                "mac",
                "mini.local",
                "--user",
                "ant",
                "--port",
                "2222",
                "--fingerprint",
                "SHA256:abc",
                "--floor",
                "high",
            ]),
            Command::Machines(MachinesCmd::Add {
                name: "mac".into(),
                address,
                fingerprint: Some("SHA256:abc".into()),
                floor: x100_core::action::Risk::High,
            })
        );
        assert!(matches!(
            parsed(&[
                "environments",
                "add",
                "mac",
                "--machine",
                "mini",
                "--purpose",
                "staging"
            ]),
            Command::Environments {
                what: EnvironmentsCmd::Add { workdir: None, .. },
                ..
            }
        ));
        for (args, says) in [
            (
                vec!["machines", "scan", "-oProxyCommand=x"],
                "unknown option",
            ),
            (vec!["machines", "scan", "a;b"], "not a host name"),
            (vec!["machines", "floor", "mac", "none"], "none"),
            (vec!["machines", "trust", "mac"], "scan HOST"),
            (
                vec!["environments", "add", "mac", "--machine", "m"],
                "--purpose",
            ),
            (
                vec!["environments", "add", "mac", "--purpose", "preview"],
                "--machine",
            ),
        ] {
            let why = p(&args).unwrap_err();
            assert!(why.contains(says), "{args:?}: {why}");
        }
    }

    #[test]
    fn usage_errors_name_the_problem() {
        assert!(p(&["send"]).unwrap_err().contains("one message"));
        assert!(p(&["frob"]).unwrap_err().contains("no command frob"));
        assert!(p(&["--nope"]).unwrap_err().contains("unknown option"));
    }
}
