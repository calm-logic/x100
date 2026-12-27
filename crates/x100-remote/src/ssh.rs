use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::future::{Future, pending};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio::time::timeout;
use x100_core::machine::{HostKey, SshHost};

use crate::address::{Address, Target};
use crate::keys::{self, KeyError, KnownHosts, PublicKey};
use crate::log::{self, Log};
use crate::marks::Chunk;
use crate::operation::{Ending, Found, NotRun, OperationId, Output, Run, RunError};
use crate::options::{self, Pin, Session};
use crate::script::{self, Script};
use crate::talk::{Heard, Talk, talk, text};
use crate::unreachable::{Unreachable, last_line};

const GRACE: Duration = Duration::from_secs(5);
const MARGIN: Duration = Duration::from_secs(30);
const START: Duration = Duration::from_secs(30);
const ANSWER: Duration = Duration::from_secs(12);
const ANSWER_KEPT: usize = 256 * 1024;
const WEEK_IN_MINUTES: &str = "10080";
const LONGEST_ENDING: Duration = Duration::from_secs(20);
const LONGEST_CONTROL_PATH: usize = 104 - 1 - ".0123456789abcdef".len();
const CONTROL_NAME: usize = "/01234567-".len() + 40;

#[derive(Debug, thiserror::Error)]
pub enum Unusable {
    #[error("`{0}` holds a character that cannot be written in an SSH option")]
    Path(PathBuf),
    #[error("`{0}` belongs to someone else or is open to others")]
    Shared(PathBuf),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

#[derive(Debug, Clone)]
pub struct Programs {
    pub ssh: PathBuf,
    pub keyscan: PathBuf,
}

impl Programs {
    pub fn in_folder(folder: &Path) -> Self {
        Self {
            ssh: folder.join("ssh"),
            keyscan: folder.join("ssh-keyscan"),
        }
    }
}

impl Default for Programs {
    fn default() -> Self {
        Self::in_folder(Path::new(""))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Lifeline {
    pub beat: Duration,
    pub silence: Duration,
}

impl Default for Lifeline {
    fn default() -> Self {
        Self {
            beat: Duration::from_secs(10),
            silence: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub system: String,
    pub architecture: String,
    pub user: String,
    pub home: String,
}

#[derive(Debug)]
pub struct Ssh {
    programs: Programs,
    config: Option<PathBuf>,
    lifeline: Lifeline,
    folder: PathBuf,
    known_hosts: KnownHosts,
    sockets: PathBuf,
}

impl Ssh {
    pub fn open(data: &Path) -> Result<Self, Unusable> {
        let folder = data.join("ssh");
        if !options::can_be_named(&folder) || !folder.is_absolute() {
            return Err(Unusable::Path(folder));
        }
        private_folder(&folder)?;
        log::remove_stale(&folder);
        let ssh = Self {
            programs: Programs::default(),
            config: None,
            lifeline: Lifeline::default(),
            known_hosts: KnownHosts::in_folder(&folder),
            sockets: sockets_for(&folder)?,
            folder,
        };
        ssh.ready_sockets()?;
        Ok(ssh)
    }

    pub fn with_programs(self, programs: Programs) -> Self {
        Self { programs, ..self }
    }

    pub fn with_config(self, config: PathBuf) -> Self {
        Self {
            config: Some(config),
            ..self
        }
    }

    pub fn with_lifeline(self, lifeline: Lifeline) -> Self {
        Self { lifeline, ..self }
    }

    pub fn sockets(&self) -> &Path {
        &self.sockets
    }

    pub async fn scan(&self, address: &Address) -> Result<Vec<HostKey>, KeyError> {
        let keys = self.offered(address).await?;
        Ok(keys.iter().map(PublicKey::host_key).collect())
    }

    pub async fn confirm(&self, address: &Address, host_key: &HostKey) -> Result<(), KeyError> {
        let offered = self.offered(address).await?;
        let Some(key) = offered.iter().find(|key| key.host_key() == *host_key) else {
            return Err(KeyError::NotOffered {
                offered: offered.iter().map(PublicKey::host_key).collect(),
            });
        };
        let name = address.name_in_known_hosts();
        let old = self.known_hosts.confirm(&name, key)?;
        if let Some(old) = old.filter(|old| old != key) {
            self.tell_connections(&old.digest_for(&name), "exit").await;
        }
        Ok(())
    }

    pub async fn forget(&self, address: &Address) -> Result<(), KeyError> {
        let name = address.name_in_known_hosts();
        if let Some(old) = self.known_hosts.forget(&name)? {
            self.tell_connections(&old.digest_for(&name), "exit").await;
        }
        Ok(())
    }

    pub async fn disconnect(&self, address: &Address) {
        self.tell_connections_to(address, "exit").await;
    }

    async fn tell_connections_to(&self, address: &Address, word: &str) {
        let name = address.name_in_known_hosts();
        if let Ok(Some(key)) = self.known_hosts.key_of(&name) {
            self.tell_connections(&key.digest_for(&name), word).await;
        }
    }

    pub async fn probe(&self, target: &Target) -> Result<Facts, Unreachable> {
        let script = Script::new("").body(script::PROBE);
        let answer = self.ask(target, script, ANSWER).await?;
        let mut lines = answer.text.splitn(4, '\n').map(str::to_owned);
        let mut next = || lines.next().filter(|line| !line.is_empty());
        let (Some(system), Some(architecture), Some(user), Some(home)) =
            (next(), next(), next(), next())
        else {
            return Err(Unreachable::ShellBroken);
        };
        Ok(Facts {
            system,
            architecture,
            user,
            home: home.trim_end_matches('\n').to_owned(),
        })
    }

    pub async fn run(
        &self,
        target: &Target,
        run: &Run,
        sink: &mut (dyn FnMut(Chunk<'_>) + Send),
        stop: impl Future<Output = ()> + Send,
    ) -> Result<(Ending, Output), RunError> {
        let limit = whole_seconds(run.limit.duration());
        let script = Script::new(run.operation.as_str())
            .set("command", run.command.as_str())
            .set("directory", run.directory.as_str())
            .set("limit", &limit.to_string())
            .set("silence", &whole_seconds(self.lifeline.silence).to_string())
            .run(&run.operation);
        let talk_to = Talk {
            script,
            starts_within: START,
            ends_within: Duration::from_secs(limit) + GRACE + MARGIN,
            beat: self.lifeline.beat,
            keep: run.keep,
        };
        let heard = self
            .talk_to(target, talk_to, sink, stop)
            .await
            .map_err(NotRun::Unreachable)?;
        how_it_ended(heard)
    }

    pub async fn find(
        &self,
        target: &Target,
        operation: &OperationId,
    ) -> Result<Found, Unreachable> {
        self.look_up(target, operation, "no").await
    }

    pub async fn end(
        &self,
        target: &Target,
        operation: &OperationId,
    ) -> Result<Found, Unreachable> {
        self.look_up(target, operation, "yes").await
    }

    pub async fn clean(&self, target: &Target) -> Result<Vec<String>, Unreachable> {
        let script = Script::new("")
            .set("minutes", WEEK_IN_MINUTES)
            .body(script::CLEAN);
        let answer = self.ask(target, script, START).await?;
        Ok(answer.text.lines().map(str::to_owned).collect())
    }

    async fn look_up(
        &self,
        target: &Target,
        operation: &OperationId,
        stop: &str,
    ) -> Result<Found, Unreachable> {
        let patience = LONGEST_ENDING;
        let script = Script::new(operation.as_str())
            .set("stop", stop)
            .set("patience", &patience.as_secs().to_string())
            .body(script::FIND);
        let within = ANSWER + patience;
        let answer = self.ask(target, script, within).await?;
        Ok(Found::from_word(&answer.word))
    }

    async fn ask(
        &self,
        target: &Target,
        script: Script,
        within: Duration,
    ) -> Result<Answer, Unreachable> {
        let talk_to = Talk {
            script,
            starts_within: within,
            ends_within: within,
            beat: within,
            keep: ANSWER_KEPT,
        };
        let heard = self
            .talk_to(target, talk_to, &mut |_| {}, pending())
            .await?;
        if heard.late {
            self.tell_connections_to(&target.address, "stop").await;
            return Err(Unreachable::TimedOut);
        }
        match heard.word {
            Some(word) => Ok(Answer {
                word,
                text: text(heard.output.stdout),
            }),
            None => Err(why_silent(&heard)),
        }
    }

    async fn talk_to(
        &self,
        target: &Target,
        talk_to: Talk,
        sink: &mut (dyn FnMut(Chunk<'_>) + Send),
        stop: impl Future<Output = ()> + Send,
    ) -> Result<Heard, Unreachable> {
        let log = Log::in_folder(&self.folder);
        let command = self.session(target, &talk_to.script, &log).await?;
        let mut heard = talk(command, talk_to, sink, stop)
            .await
            .map_err(|e| no_program(&self.programs.ssh, &e))?;
        heard.ssh_said = log.said();
        Ok(heard)
    }

    async fn session(
        &self,
        target: &Target,
        script: &Script,
        log: &Log,
    ) -> Result<Command, Unreachable> {
        let name = target.address.name_in_known_hosts();
        let key = self
            .known_hosts
            .key_of(&name)
            .map_err(|e| ssh_said(format!("x100's list of known hosts cannot be read: {e}")))?
            .filter(|key| key.host_key() == target.host_key)
            .ok_or(Unreachable::HostKeyUnknown)?;
        self.ready_sockets().map_err(|e| ssh_said(e.to_string()))?;
        let hosts = log.hosts();
        key.pin(&name, &hosts)
            .map_err(|e| ssh_said(format!("could not pin the confirmed host key: {e}")))?;
        let session = Session {
            config: &self.config().map_err(|e| ssh_said(e.to_string()))?,
            log: log.path(),
            log_level: "ERROR",
            known_ways_past: &self.known_ways_past_the_host_key().await?,
            known_hosts: &hosts,
            sockets: &self.sockets,
            key_digest: &key.digest_for(&name),
            address: &target.address,
        };
        let mut command = Command::new(&self.programs.ssh);
        command.args(session.arguments(&script.loader()));
        Ok(command)
    }

    fn config(&self) -> Result<PathBuf, Unusable> {
        if let Some(path) = self.config.as_deref()
            && !options::can_be_included(path)
        {
            return Err(Unusable::Path(path.to_path_buf()));
        }
        let text = options::config_text(self.config.as_deref());
        let digest = keys::short_digest(text.as_bytes());
        let path = self.folder.join(format!("config-{digest}"));
        if fs::read_to_string(&path).is_ok_and(|found| found == text) {
            return Ok(path);
        }
        let new = self.folder.join(format!("config-{}", script::nonce()));
        fs::write(&new, text).map_err(failed(&new))?;
        fs::rename(&new, &path).map_err(failed(&path))?;
        Ok(path)
    }

    fn ready_sockets(&self) -> Result<(), Unusable> {
        private_folder(&self.sockets)?;
        if owner(&self.sockets)? == owner(&self.folder)? {
            Ok(())
        } else {
            Err(Unusable::Shared(self.sockets.clone()))
        }
    }

    async fn offered(&self, address: &Address) -> Result<Vec<PublicKey>, KeyError> {
        let place = self.resolved(address).await?;
        let said = self
            .output(
                &self.programs.keyscan,
                [
                    "-T".into(),
                    "5".into(),
                    "-p".into(),
                    place.port.into(),
                    "--".into(),
                    place.host.as_str().into(),
                ],
            )
            .await?;
        let keys = keys::from_keyscan(&said.stdout);
        if keys.is_empty() {
            return Err(self.why_no_key(address).await.into());
        }
        Ok(keys)
    }

    async fn resolved(&self, address: &Address) -> Result<Place, KeyError> {
        let mut line = Vec::new();
        let config = self.config().map_err(|e| ssh_said(e.to_string()))?;
        line.extend(options::config_arguments(&config));
        line.extend(options::address_arguments(address));
        let said = self.ask_ssh_itself(line).await?;
        let value = |name: &str| {
            said.stdout
                .lines()
                .filter_map(|line| line.split_once(' '))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_owned())
        };
        let through = |name: &str| value(name).is_some_and(|way| way != "none");
        if through("proxyjump") || through("proxycommand") {
            return Err(KeyError::BehindAnother);
        }
        let host = value("hostname").and_then(|host| SshHost::try_from(host).ok());
        let port = value("port").filter(|port| port.parse::<u16>().is_ok());
        match (host, port) {
            (Some(host), Some(port)) => Ok(Place { host, port }),
            _ => Err(Unreachable::from_ssh(&said.stderr).into()),
        }
    }

    async fn known_ways_past_the_host_key(&self) -> Result<Vec<Pin>, Unreachable> {
        let mut known = Vec::new();
        for way in options::WAYS_PAST_THE_HOST_KEY.iter().copied() {
            let mut line = options::config_arguments(Path::new("/dev/null"));
            line.extend(options::pin(way));
            line.extend(["--".into(), "x100".into()]);
            let said = self.ask_ssh_itself(line).await?;
            let takes = options::takes(way, &said.stdout, &said.stderr).ok_or_else(|| {
                ssh_said(format!(
                    "x100 could not find out whether `ssh` can skip the machine's host key: {}",
                    last_line(&said.stderr)
                ))
            })?;
            if takes {
                known.push(way);
            }
        }
        Ok(known)
    }

    async fn why_no_key(&self, address: &Address) -> Unreachable {
        let config = match self.config() {
            Ok(config) => config,
            Err(reason) => return ssh_said(reason.to_string()),
        };
        let known_ways_past = match self.known_ways_past_the_host_key().await {
            Ok(known) => known,
            Err(reason) => return reason,
        };
        let log = Log::in_folder(&self.folder);
        let session = Session {
            config: &config,
            log: log.path(),
            log_level: "VERBOSE",
            known_ways_past: &known_ways_past,
            known_hosts: Path::new("/dev/null"),
            sockets: &self.sockets,
            key_digest: "scanning",
            address,
        };
        let asked = self.output(&self.programs.ssh, session.arguments("exit"));
        if let Err(reason) = asked.await {
            return reason;
        }
        match Unreachable::from_ssh(&log.said()) {
            Unreachable::HostKeyChanged => {
                ssh_said("the machine answered but gave no host key".to_owned())
            }
            reason => reason,
        }
    }

    async fn ask_ssh_itself(&self, line: Vec<OsString>) -> Result<Said, Unreachable> {
        let ssh = &self.programs.ssh;
        let answer = self.output(ssh, [OsString::from("-G")].into_iter().chain(line));
        answer.await.map_err(|reason| match reason {
            Unreachable::TimedOut => ssh_said(format!(
                "`{} -G`, which only reads the SSH config on this computer, did not end within {} s",
                ssh.display(),
                START.as_secs()
            )),
            reason => reason,
        })
    }

    async fn output(
        &self,
        program: &Path,
        arguments: impl IntoIterator<Item = OsString>,
    ) -> Result<Said, Unreachable> {
        let finished = Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        let output = timeout(START, finished)
            .await
            .map_err(|_| Unreachable::TimedOut)?
            .map_err(|e| no_program(program, &e))?;
        Ok(Said {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    async fn tell_connections(&self, key_digest: &str, word: &str) {
        let Ok(entries) = fs::read_dir(&self.sockets) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with(key_digest) {
                continue;
            }
            let mut line = options::config_arguments(Path::new("/dev/null"));
            line.extend([
                "-o".into(),
                options::control_option(&entry.path()),
                "-O".into(),
                word.into(),
                "--".into(),
                "x100".into(),
            ]);
            let _ = self.output(&self.programs.ssh, line).await;
        }
    }
}

struct Answer {
    word: String,
    text: String,
}

struct Place {
    host: SshHost,
    port: String,
}

struct Said {
    stdout: String,
    stderr: String,
}

fn how_it_ended(heard: Heard) -> Result<(Ending, Output), RunError> {
    let Some(word) = &heard.word else {
        if !heard.started && !heard.late {
            let reason = why_silent(&heard);
            if reason.shows_nothing_ran() {
                return Err(NotRun::Unreachable(reason).into());
            }
        }
        return Err(lost(heard));
    };
    match word.as_str() {
        "already-started" => return Err(RunError::AlreadyStarted),
        "unchecked" => return Err(RunError::Unchecked),
        _ => {}
    }
    match Found::from_word(word) {
        Found::Over(ending) => Ok((ending, heard.output)),
        Found::NotRun(reason) => Err(reason.into()),
        Found::Barred => Err(NotRun::EndedFirst.into()),
        Found::Running | Found::Unknown => Err(lost(heard)),
    }
}

fn lost(heard: Heard) -> RunError {
    let said = if heard.late {
        "the machine stopped answering".to_owned()
    } else if heard.word.is_some() {
        "the machine has no record of how it ended".to_owned()
    } else if heard.started {
        "the connection ended before the command did".to_owned()
    } else {
        why_silent(&heard).to_string()
    };
    RunError::Lost {
        said,
        output: heard.output,
    }
}

fn why_silent(heard: &Heard) -> Unreachable {
    match heard.exit {
        Some(255) | None if heard.ssh_said.trim().is_empty() => ssh_said(format!(
            "it gave no reason, and the last line the account's shell there printed was: {}",
            last_line(&heard.noise)
        )),
        Some(255) | None => Unreachable::from_ssh(&heard.ssh_said),
        Some(_) => Unreachable::ShellBroken,
    }
}

fn no_program(program: &Path, e: &io::Error) -> Unreachable {
    ssh_said(format!("`{}` could not be started: {e}", program.display()))
}

fn ssh_said(said: String) -> Unreachable {
    Unreachable::Ssh { said }
}

fn whole_seconds(duration: Duration) -> u64 {
    duration.as_secs() + u64::from(duration.subsec_nanos() > 0 || duration.is_zero())
}

fn sockets_for(folder: &Path) -> Result<PathBuf, Unusable> {
    if folder.as_os_str().len() + CONTROL_NAME <= LONGEST_CONTROL_PATH {
        return Ok(folder.to_path_buf());
    }
    let user = owner(folder)?;
    let digest = keys::short_digest(folder.as_os_str().as_encoded_bytes());
    Ok(PathBuf::from(format!("/tmp/x100-{user}-{digest}")))
}

fn owner(folder: &Path) -> Result<u32, Unusable> {
    Ok(fs::symlink_metadata(folder).map_err(failed(folder))?.uid())
}

fn private_folder(folder: &Path) -> Result<(), Unusable> {
    let made = DirBuilder::new().recursive(true).mode(0o700).create(folder);
    made.map_err(failed(folder))?;
    let found = fs::symlink_metadata(folder).map_err(failed(folder))?;
    if !found.is_dir() || found.mode() & 0o077 != 0 {
        return Err(Unusable::Shared(folder.to_path_buf()));
    }
    Ok(())
}

fn failed(path: &Path) -> impl FnOnce(io::Error) -> Unusable + '_ {
    move |source| Unusable::Io {
        path: path.to_path_buf(),
        source,
    }
}
