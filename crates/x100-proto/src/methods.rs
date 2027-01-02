use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{ErrorCode, RpcError};
use crate::types::*;
use crate::{EventNotice, SubscriptionClosed, TerminalNotice, ThreadNotice};

pub trait Method: Serialize + DeserializeOwned {
    const NAME: &'static str;
    type Result: Serialize + DeserializeOwned;
    const ERRORS: &'static [ErrorCode];
}

#[derive(Debug, Clone, Copy)]
pub struct MethodInfo {
    pub name: &'static str,
    pub summary: &'static str,
    pub params: &'static str,
    pub result: &'static str,
    pub errors: &'static [ErrorCode],
}

macro_rules! methods {
    ($(
        $(#[doc = $doc:literal])+
        $variant:ident, $name:literal, $params:ty => $result:ty, [$($err:ident),*];
    )*) => {
        #[derive(Debug, Clone, PartialEq)]
        pub enum Call {
            $($variant($params),)*
        }

        $(
            impl Method for $params {
                const NAME: &'static str = $name;
                type Result = $result;
                const ERRORS: &'static [ErrorCode] = &[$(ErrorCode::$err),*];
            }

            impl From<$params> for Call {
                fn from(p: $params) -> Call {
                    Call::$variant(p)
                }
            }
        )*

        pub const METHODS: &[MethodInfo] = &[$(MethodInfo {
            name: $name,
            summary: concat!($($doc, "\n"),+),
            params: stringify!($params),
            result: stringify!($result),
            errors: &[$(ErrorCode::$err),*],
        }),*];

        impl Call {
            pub fn method(&self) -> &'static str {
                match self {
                    $(Call::$variant(_) => $name,)*
                }
            }

            pub fn params(&self) -> Value {
                match self {
                    $(Call::$variant(p) => serde_json::to_value(p).expect("params serialise"),)*
                }
            }

            pub fn parse(method: &str, params: Value) -> Result<Call, RpcError> {
                match method {
                    $($name => serde_json::from_value(params)
                        .map(Call::$variant)
                        .map_err(|e| RpcError::new(ErrorCode::InvalidParams, e.to_string())),)*
                    other => Err(RpcError::new(
                        ErrorCode::MethodNotFound,
                        format!("no method `{other}`"),
                    )),
                }
            }
        }

        pub fn reserialize_result(method: &str, value: Value) -> Result<Value, RpcError> {
            match method {
                $($name => serde_json::from_value::<$result>(value)
                    .map(|r| serde_json::to_value(r).expect("results serialise"))
                    .map_err(|e| RpcError::new(ErrorCode::InvalidParams, e.to_string())),)*
                other => Err(RpcError::new(
                    ErrorCode::MethodNotFound,
                    format!("no method `{other}`"),
                )),
            }
        }
    };
}

methods! {
    /// The first request on a connection. The client gives its protocol version and build; the
    /// daemon answers with its own if they are the same, and refuses with its welcome as the
    /// error's data if not.
    Hello, "hello", Hello => Welcome, [UnsupportedProtocol];

    /// Subscribes to the daemon's log and every project's. Without `resume` the result carries a
    /// snapshot, and every event notified on the subscription is after it, once, in order, per log.
    /// With `resume`, the events after the cursor are notified first and the result carries no
    /// snapshot. A project created later is followed from its first event. With `only`, just the
    /// projects it names are followed, and one created later is not. One of them that `resume`
    /// does not name comes whole in `added`, and one that is not open is left out.
    Subscribe, "events.subscribe", Subscribe => Subscribed, [Rejected];

    /// Ends a subscription, of events, of a thread or of a terminal.
    Unsubscribe, "unsubscribe", Unsubscribe => Done, [UnknownSubscription];

    /// Reads a page of the daemon's log or a project's: newest first for the Log tab, or oldest
    /// first from a point.
    ReadLog, "events.read", ReadLog => LogPage, [NotFound];

    /// Lists the threads of a project, or of one agent or task: each run's own, across its lease
    /// generations, and each subagent's under it, with its task, model, times, state and whether
    /// its capture is partial.
    ListThreads, "threads.list", ListThreads => ThreadList, [NotFound];

    /// Where an agent's input tokens go, by tool: for every tool call in the project's runs, or in
    /// one agent's if `agent` is given, the call's input and result in estimated tokens (about
    /// four ASCII characters or one other character a token), and how many later model requests
    /// carried the result before the conversation was compacted, resumed as a new one or ended.
    /// A subagent's conversation is counted in its own context. The answer holds the totals, a
    /// row for each tool and for each shell program (the command's real program, and how many
    /// calls were piped through `head` or `tail`), the twenty calls that were carried most with
    /// where each sits in its thread, and `input_tokens`, the input the project or agent was
    /// billed for, which the shares are read against. It is derived on read from the threads.
    ReadToolUsage, "usage.tools", ReadToolUsage => x100_core::tool_usage::ToolUsage, [NotFound];

    /// Lists every run of a project, oldest first, as the lineage from the project lead: each
    /// run's id, its parent run, its agent's id and name, its purpose, the task it holds and that
    /// task's title (the project's name for a run that holds none), its state (opened, working,
    /// waiting, warm, ended or failed), its latest lease's harness, model and effort, when it
    /// opened, was last active and ended, and what it spent. A run that continues an earlier one
    /// names it in `continues`. `reuse_refused` says why its delegator's `delegate` with `reuse`
    /// would refuse it, by the same rule `delegate` applies, and is left out when it would not.
    ListRuns, "runs.list", ListRuns => RunList, [NotFound];

    /// Searches thread passages or reads a bounded window around a typed reference.
    SearchThreads, "threads.search", SearchThreads => ThreadMatches, [NotFound];

    /// Reads a page of one thread after a per-thread position cursor. Rows come from the unified
    /// `thread_items` table in position order, including gate actions and landings. `more` says
    /// whether the thread held more than the page.
    ReadThread, "threads.read", ReadThread => ThreadPage, [NotFound];

    /// Lists a project's open needs, oldest first: the cards in its lead thread that wait for
    /// the builder and are not settled, each the stored row with the ids its buttons act on.
    /// Held actions, held merges and questions wait in the dock and are not among them.
    OpenNeeds, "needs.open", OpenNeeds => NeedList, [NotFound];

    /// Lists everything that waits for the builder in every project that is not archived, oldest
    /// first, in the words the clients show: held actions, merges to review, checks that could not
    /// run, questions and the cards of `needs.open`. `detail` is what a held action would do, how
    /// much a merge changes and what the agent reported of it, or the end of a check's output.
    /// `why` is why an action is held, and `risk` how risky it was rated. `cut` says that a text
    /// was over 4,000 characters and ends early. `asks_for_a_path` marks a request that a paired
    /// phone may deny and not approve.
    ListWaiting, "waiting.list", ListWaiting => WaitingList, [];

    /// Lists a project's tasks without the rest of the project, in the order of the task tree:
    /// each task after the task it is part of. `state` is its status in the words the clients
    /// show, such as `Check failed` for one in review. `live` says that its agent is at work on
    /// it now. `note` is the last progress its agent told. `needs_you` counts what waits for the
    /// builder on it. A title or a note over 300 characters is cut. What was said on a task is
    /// its own thread, read with `threads.read`.
    ListTasks, "tasks.list", ListTasks => TaskList, [NotFound];

    /// What a client needs to show and write the project lead's chat without the rest of the
    /// project. `run` is the lead's latest run, whose thread holds its work, and `phase` what it
    /// is doing. `pick` is the model and effort picked for the lead, and `models` those that the
    /// project's harnesses offer. `conversations` are the chat's, and `messages` pairs each message
    /// outside the first conversation with the conversation it is in. From each position in
    /// `turns` on, the lead's work belongs to the conversation named there, or to the first one if
    /// none is. From each position in `narration` on, the lead's own text is shown or hidden.
    /// `held_back` are the reports that are not shown before their review ends.
    ReadChatOverview, "chat.overview", ReadChatOverview => ChatOverview, [NotFound];

    /// Follows a thread: the rows after `after` are notified first, then new or updated rows as
    /// `thread_items` gains them. The result returns current rows at the requested `refresh`
    /// positions at or before `after`, from the same snapshot as the backlog.
    SubscribeThread, "threads.subscribe", SubscribeThread => ThreadSubscribed, [NotFound];

    /// Reads a page of a run's terminal, after a position. Each lease generation of the run has its
    /// own terminal: `generation` names one, and without it the run's latest generation is read.
    ReadTerminal, "terminal.read", ReadTerminal => TerminalPage, [NotFound];

    /// Follows the terminal of one lease generation of a run, the latest when `generation` is left
    /// out: the chunks after `after` are notified first, then new ones as they are written, with
    /// none missed or repeated. A generation with no terminal is `not_found`.
    SubscribeTerminal, "terminal.subscribe", SubscribeTerminal => TerminalSubscribed, [NotFound];

    /// Sets the terminal of a run's live lease to `cols` by `rows`, the cells a viewer's pane holds,
    /// and its program redraws itself at that size. The resize is recorded among the lease's chunks
    /// where the program's output starts to follow it, and a size the terminal has already records
    /// nothing. It is the only thing a viewer sends a terminal. A run with no terminal is
    /// `not_found`, one with no live lease `wrong_state`, and a size outside 20 by 5 to 1000 by 500
    /// `rejected`.
    ResizeTerminal, "terminal.resize", ResizeTerminal => Done, [NotFound, WrongState, Rejected];

    /// The daemon's state as a one-off read, for a command that does not subscribe.
    GetDaemon, "daemon.get", GetDaemon => x100_core::fold::DaemonState, [];

    /// Changes one of the daemon's settings. Which decision model classifies is changed with
    /// `decision_model.connect` and `.disconnect` only, and Homebox and GitHub with
    /// `integrations.*`: each is `rejected` here.
    SetDaemonSetting, "daemon.set_setting", SetDaemonSetting => Done, [Rejected];

    /// Moves the clock of a daemon started with `--fake-clock` to `at`, fires every job then due,
    /// and answers once each has been acted on. For tests and scripted runs: a daemon on the real
    /// clock answers `wrong_state`, and a time before the clock's is `rejected`.
    SetClock, "daemon.set_clock", SetClock => Done, [WrongState, Rejected];

    /// Every machine x100 knows: the one the daemon runs on, and those the builder added, each with
    /// how it is reached, its confirmed host key's fingerprint, its risk floor and its last known
    /// health.
    ListMachines, "machines.list", ListMachines => MachineList, [];

    /// Asks a machine for its SSH host keys and returns their fingerprints, for the builder to
    /// compare with the machine's own. Nothing is trusted or recorded. `wrong_state` says why the
    /// machine gave none.
    ScanMachine, "machines.scan", ScanMachine => HostKeysOffered, [WrongState];

    /// Adds a machine reached over SSH, with the host key the builder compared and confirmed. The
    /// key is read again and `rejected` unless the machine still offers it, as is a name or an
    /// address another machine has. Every command there is rated at least `risk_floor`. No agent
    /// may use the machine until the builder gives a project an environment on it, and it never
    /// runs agents.
    AddMachine, "machines.add", AddMachine => MachineJoined, [WrongState, Rejected];

    /// Confirms the host key a machine offers now, in place of the one confirmed before. Until
    /// then a machine whose key changed runs nothing.
    ConfirmMachine, "machines.confirm", ConfirmMachine => Done, [NotFound, WrongState, Rejected];

    /// Connects to a machine once, answers what was found, and records it when it differs from
    /// what was known. Once a changed host key was found, the answer stays `host_key_changed` until
    /// `machines.confirm`.
    ProbeMachine, "machines.probe", ProbeMachine => MachineProbed, [NotFound, WrongState];

    /// Sets the least risk every command on a machine is rated at.
    SetMachineRiskFloor, "machines.set_risk_floor", SetMachineRiskFloor => Done, [NotFound, WrongState];

    /// Removes a machine and forgets its host key. `wrong_state` while a project has an
    /// environment on it, and for the machine the daemon runs on.
    RemoveMachine, "machines.remove", RemoveMachine => Done, [NotFound, WrongState];

    /// Sets the most live connections a machine may run.
    SetMachineCap, "machines.set_cap", SetMachineCap => Done, [NotFound, Rejected];

    /// The machine's free memory and disk now, and its live connections. A client polls it while it
    /// shows them: room is measured, not recorded.
    GetRoom, "machines.room", GetRoom => MachineRoom, [];

    /// Looks for harnesses on this machine again, and returns every one found.
    RescanHarnesses, "harnesses.rescan", RescanHarnesses => Rescanned, [Unavailable];

    /// The builder releases an account's usage window that holds work back, when x100 held it
    /// wrongly. The window is left empty, with no reset and no limit, until the harness next
    /// reports it, and the reply says what it held. A window the account does not have is
    /// `not_found`, and one that holds no work back is `wrong_state`.
    ReleaseWindow, "harnesses.release_window", ReleaseWindow => WindowReleased, [NotFound, WrongState];

    /// Connects a provider account (Claude Code, Codex or Antigravity) with its own local login
    /// directory or API key so multiple accounts per provider can run with seamless handover. An
    /// API key goes to the vault scoped to the provider's host and is never returned.
    ConnectHarness, "harnesses.connect", ConnectHarness => HarnessConnected, [Rejected, Unavailable];

    /// Disconnects a builder-connected harness account and removes its vault key if it used one.
    DisconnectHarness, "harnesses.disconnect", DisconnectHarness => Done, [NotFound];

    /// Adds a credential. The value goes to the vault and is never returned by any method.
    AddCredential, "credentials.add", AddCredential => CredentialAdded, [Rejected];

    /// Replaces a credential's value, keeping its reference and scope.
    ReplaceCredential, "credentials.replace", ReplaceCredential => Done, [NotFound];

    /// Sets the hosts, commands and projects a credential may be used for.
    ScopeCredential, "credentials.set_scope", ScopeCredential => Done, [NotFound];

    /// Removes a credential and its value. Removing the decision model's key disconnects it.
    RemoveCredential, "credentials.remove", RemoveCredential => Done, [NotFound];

    /// Connects a decision model to classify the actions no rule covers and to rate each new
    /// project's first message. The key goes to the vault, scoped to the provider's host alone and
    /// to no project, so no agent can use it, and is never returned by any method. A decision model already connected is replaced and its
    /// key removed. A key too short to tell apart in output is `rejected`.
    ConnectDecisionModel, "decision_model.connect", ConnectDecisionModel => DecisionModelConnected, [Rejected];

    /// Disconnects a decision model provider (or all configured providers when `provider` is
    /// omitted) and removes its key. With none enabled, nothing is classified: an unruled read
    /// goes through and an unruled write waits for the builder.
    DisconnectDecisionModel, "decision_model.disconnect", DisconnectDecisionModel => Done, [];

    /// Enables or disables a configured decision model provider without removing its key.
    SetDecisionModelEnabled, "decision_model.set_enabled", SetDecisionModelEnabled => Done, [NotFound];

    /// Lists the integrations x100 supports, Homebox and GitHub, each with its connection if it
    /// has one and the ways it can be connected on this machine now. Finding a local Homebox and
    /// a logged-in `gh` only reads: neither key nor token is read.
    ListIntegrations, "integrations.list", ListIntegrations => IntegrationList, [];

    /// Connects Homebox, replacing one connected before. `local` runs one fixed command in the
    /// Homebox container on this machine, which mints an edit key named x100; the client asks the
    /// builder first. `address` takes a host address and an API key made there, checked with
    /// Homebox before it is kept. Either key goes to the vault, scoped to that Homebox's host and
    /// port and to no project, and is never returned by any method. No local Homebox, or a key
    /// Homebox refuses, is `rejected`.
    ConnectHomebox, "integrations.connect_homebox", ConnectHomebox => HomeboxConnected, [Rejected, Unavailable];

    /// Connects the local glab CLI after checking its sign-in to gitlab.com.
    ConnectGitLab, "integrations.connect_gitlab", ConnectGitLab => Done, [Rejected];

    /// Connects GitHub, where a project's repository is created and pushed so Homebox can deploy
    /// it. `local_gh` uses the `gh` command line logged in here, whose token the daemon never
    /// reads. `device_flow` starts GitHub's device flow and answers with the code the builder
    /// enters at GitHub; it is `unavailable` until an OAuth app for x100 is registered and its
    /// client id given to the daemon.
    ConnectGitHub, "integrations.connect_github", ConnectGitHub => GitHubConnecting, [Rejected, Unavailable];

    /// Disconnects an integration and removes its key from the vault. Projects keep their links.
    /// A key minted in a local Homebox stays there until removed in Homebox's Identities.
    DisconnectIntegration, "integrations.disconnect", DisconnectIntegration => Done, [];

    /// The connected Homebox's projects, for a project's link to be chosen from. With none
    /// connected, `wrong_state`; when Homebox cannot be asked, `unavailable`.
    ListHomeboxProjects, "integrations.homebox_projects", ListHomeboxProjects => HomeboxProjects, [WrongState, Unavailable];

    /// Lists projects with the sidebar's line for each, and how many things wait for the builder.
    /// `last` is the latest message or report in the project's chat, cut at 300 characters.
    ListProjects, "projects.list", ListProjects => ProjectList, [];

    /// One project's state as a one-off read.
    GetProject, "projects.get", GetProject => x100_core::fold::ProjectState, [NotFound];

    /// Creates a named project with its repository ready for work. The source names a new
    /// project, an existing folder, or a repository to clone. A provider clone needs an
    /// authenticated local CLI connected in Settings. Creation requires an available harness.
    /// The first message starts the project lead.
    CreateProject, "projects.create", CreateProject => ProjectCreated, [Rejected, Unavailable];

    /// Renames a project. Its intent and code directory stay.
    RenameProject, "projects.rename", RenameProject => Done, [NotFound, WrongState, Rejected];

    /// Renames, removes or forks a project conversation. A fork returns a new target and sends no input. Removal keeps project tasks and the log.
    EditConversation, "chat.edit", EditConversation => EditedConversation, [NotFound, WrongState, Rejected];

    /// Archives or unarchives a project in the sidebar.
    ArchiveProject, "projects.archive", ArchiveProject => Done, [NotFound];

    /// Permanently deletes a project and its local x100 data (event log, files, skills,
    /// worktrees, and project-scoped credentials). Remote Homebox infrastructure and the remote
    /// GitHub repository are preserved unless explicitly requested.
    DeleteProject, "projects.delete", DeleteProject => Done, [NotFound, WrongState, Rejected, Unavailable];

    /// Changes a project setting: Ask me about, the total budget, the effort range every
    /// connection runs within, whether a
    /// harness and model are allowed, whether merges wait for the builder's review, the check
    /// command that must pass before a merge, the command run
    /// after x100 merges into main (`rejected` if either fails its checks), whether the project
    /// keeps specs, or the folder its spec files are in (`rejected` if it is not a folder of the
    /// repository named from its root). Turning specs off leaves the files as they are. Turning one off hands
    /// the work of connections using it on. The
    /// Homebox link is changed with `projects.link_homebox` and `.unlink_homebox`, and the
    /// repository is x100's to record: each is `rejected` here.
    ChangeProjectSetting, "projects.set", ChangeProjectSetting => Done, [NotFound, Rejected];

    /// Sets an environment's HTTP capability by vault reference, or removes it with `null`.
    SetEnvironmentHttp, "environments.set_http", SetEnvironmentHttp => Done, [NotFound, WrongState, Rejected];

    /// Lets a project's agents run commands on a machine, as the account its SSH login uses. Agents
    /// call the environment by `name`. Commands start in `workdir`, absolute or from the account's
    /// home, which is the default. It is where they start and does not contain them. `purpose` sets
    /// how their risk is rated: production always asks.
    GrantMachine, "environments.grant_machine", GrantMachine => MachineGranted, [NotFound, WrongState, Rejected];

    /// Takes a machine environment away from a project.
    WithdrawMachine, "environments.withdraw_machine", WithdrawMachine => Done, [NotFound];

    /// Records that the builder checked the upstream outcome of an unknown write.
    ReconcileEnvironmentHttp, "environments.reconcile_http", ReconcileEnvironmentHttp => Done, [NotFound, WrongState];

    /// Links a project to a project of the connected Homebox, found by its name or its
    /// repository's full name, deploying to `environment` (production unless named). A name that
    /// finds none or several is `rejected` with the choices.
    LinkHomebox, "projects.link_homebox", LinkHomebox => HomeboxLinked, [NotFound, WrongState, Rejected, Unavailable];

    /// Removes a project's link to Homebox.
    UnlinkHomebox, "projects.unlink_homebox", UnlinkHomebox => Done, [NotFound];

    /// The builder deploys a project's main branch through Homebox, and the answer comes when it
    /// is live or has failed. A project not on GitHub yet gets a private repository first, is
    /// added to Homebox and linked. Without Homebox and GitHub connected it is `wrong_state`, and
    /// a deploy that fails is `rejected` with why.
    DeployProject, "projects.deploy", DeployProject => ProjectDeployed, [NotFound, WrongState, Rejected];

    /// Starts or restarts the project's preview server on its main branch using its recorded
    /// preview command and port, and returns the loopback URL where the builder reaches it.
    /// `wrong_state` when the project has no code directory or no recorded preview command.
    StartPreview, "projects.start_preview", StartPreview => PreviewStarted, [NotFound, WrongState, Unavailable];

    /// Stops the project's daemon-managed preview server, if one is running.
    StopPreview, "projects.stop_preview", StopPreview => Done, [NotFound];

    /// The builder runs the project's after-merge command now, on main as it is, and the answer
    /// names the commit it runs for. Its start and end are in the log as a merge's run's are.
    /// `wrong_state` when the project has no after-merge command or a run is under way.
    RunAfterMerge, "projects.run_after_merge", RunAfterMerge => AfterMergeRunning, [NotFound, WrongState];

    /// Reflect now: delegates a reflection task to the project lead over the signals since the last one.
    /// It runs beside the project lead's other work. `wrong_state` before the project is set up, and
    /// while another reflection is still open.
    Reflect, "projects.reflect", Reflect => Reflecting, [NotFound, WrongState, Unavailable];

    /// The builder pauses a project: no turn starts and no connection is started until it is resumed,
    /// and the jobs that would start one wait. A turn already running is left to end. Refused if
    /// it is paused already.
    PauseProject, "projects.pause", PauseProject => Done, [NotFound, WrongState];

    /// The builder resumes a paused project. The same agents carry on with the same tasks, and
    /// the deadlines that fell in the pause move later by its length.
    ResumeProject, "projects.resume", ResumeProject => Done, [NotFound, WrongState];

    /// The builder stops a task with its whole branch of the tree, or an agent with every task it
    /// holds. Every connection working under it ends at once, its work stays on its branch and in its
    /// worktree, and the task's delegator is told. Answered once those connections have ended.
    StopWork, "projects.stop", StopWork => Done, [NotFound, WrongState];

    /// The builder starts stopped work again: the same agents carry on with the same tasks.
    StartWorkAgain, "projects.start_again", StartWorkAgain => Done, [NotFound, WrongState];

    /// The builder stops everything: every project is paused and every connection ends at once.
    /// Resuming a project starts its work again. Answered once every connection has ended.
    StopEverything, "daemon.stop_everything", StopEverything => Done, [];

    /// Sends a message to the project lead, with files already uploaded attached. A message opens
    /// no task. The project lead answers it in the chat, adds it to work under
    /// way, or opens new work in the task tree. Each path the body names with `@` (`@/a/path`,
    /// `@~/a/path`, or quoted, `@"/a path"`) is granted read-write to every sandbox of the project
    /// as the message arrives, before the project lead's turn on it, and the answer and a notice in the
    /// chat say where each leads. One that does not exist, that is, holds or leads to a
    /// credential location, x100's own data or the project's own folder, or that is written
    /// without quotes and could be read as a longer path that exists too, is `rejected` naming
    /// why, and the message is not sent. `pick`, the model and effort the builder picked for the
    /// project lead, becomes the project's pick (`project.chat_pick`) from this message on, the project lead's
    /// only pin; an empty pick is Auto, and no `pick` leaves it as it is. With `fix_subagents` and
    /// a model, every other agent of the project runs on that model too, each at its own effort;
    /// left out, it is off. A model no allowed harness offers is `rejected`. A question of the project
    /// lead's takes one answer: with `in_reply_to` naming one already answered, it is `wrong_state` and
    /// the message is not sent.
    /// `target` is `"primary"`, `"new"` or `{"thread":"msg_..."}` with the opening message id.
    /// Omit it to follow the message being answered or use the first conversation. A different
    /// target from the reply is rejected. The first send starts the primary conversation.
    SendChat, "chat.send", SendChat => ChatSent, [NotFound, WrongState, Rejected];

    /// The builder takes back a path given to the project's agents, named as the grant names it.
    /// Answered once every connection of the project that might see it has ended, a turn under way
    /// too, and every sandbox that showed it is gone; each agent goes on in a new one. A path not
    /// granted is `not_found`.
    RevokeAccess, "projects.revoke_access", RevokeAccess => Done, [NotFound];

    /// Comments on a task at any level, or on evidence, which shares its task's thread. The agent
    /// that owns the task is woken to act on the comment and answer in the same thread. With `at`, the
    /// comment is on a line of the task's merge as `merges.diff` showed it, a line it leaves or,
    /// with `removed`, one it removes, and goes to the agent the branches' history says wrote the
    /// line or removed it. A target that is not in the project is `not_found`; an empty comment,
    /// a reply to a comment not in that thread, or a line not in the merge made ready now,
    /// `rejected`.
    PostComment, "comments.post", PostComment => CommentPosted, [NotFound, Rejected, WrongState];

    /// One page of a task's merge, made ready and not landed: every file it changes with its
    /// counts, and this page's files with their lines, against what it goes into as it was when
    /// the merge was made. Read from the project's repository, so nothing of it is in the log. A
    /// binary file, a generated one and one with over 2,000 changed lines are named, not shown.
    /// A task that is not being merged, or a page past the last, is `not_found`; one whose merge
    /// is not made ready yet, `wrong_state`.
    ReadMergeDiff, "merges.diff", ReadMergeDiff => x100_core::review::MergeDiff, [NotFound, WrongState, Rejected];

    /// The builder sends back a merge held for review, or one whose check could not run, with a
    /// note. The task goes back to its assignee; each comment the builder left on a line since the
    /// work was reported reopens the task its writer did the line in, and the finished tasks
    /// between, so the change comes up the tree as the work did. A merge not waiting for the
    /// builder is `wrong_state`.
    SendBackMerge, "merges.send_back", SendBackMerge => Done, [NotFound, WrongState];

    /// The builder runs a check that could not run, or ran past its limit, once more, on the
    /// merge made ready again on what it goes into now. Answered once it has started. A check
    /// not waiting for the builder is `wrong_state`.
    CheckAgain, "merges.check_again", CheckAgain => Done, [NotFound, WrongState, Rejected];

    /// Applies issue patches in order and returns the outcome of each patch.
    UpdateTasks, "tasks.update", UpdateTasks => Vec<TaskEditResult>, [NotFound, WrongState, Rejected];

    /// The project's spec files: each Markdown file under the spec folder at main's head, with its
    /// headings, their anchors and the tasks that link each, and the links whose heading main no
    /// longer has. Read through git, not a worktree, so a branch's edit is not listed until it
    /// lands. With specs off in the project's settings it is `wrong_state`.
    ListSpecs, "specs.list", ListSpecs => x100_core::spec::SpecList, [NotFound, WrongState, Rejected];

    /// One spec file's text at main's head and the commit it was read at. A path outside the spec
    /// folder, or one main does not have, is `not_found`; with specs off, `wrong_state`.
    ReadSpec, "specs.read", ReadSpec => x100_core::spec::SpecText, [NotFound, WrongState, Rejected];

    /// Creates raised tasks in order. The request id identifies a creation across retries.
    CreateTasks, "tasks.create", CreateTasks => Vec<TaskEditResult>, [NotFound, WrongState, Rejected];

    /// The builder sets or changes a task's size, 1 to 5, and says why: the change is an event
    /// by the builder and shows in the task's timeline. A size outside 1 to 5 is
    /// `invalid_params`; an empty reason, or the size the task already has, is `rejected`; a task
    /// that is Done or Discarded is `wrong_state`. The agents change a size with their
    /// `task` tool's `size`, and only a task's delegator may.
    ChangeTaskSize, "tasks.set_size", ChangeTaskSize => Done, [NotFound, WrongState, Rejected];

    /// The builder approves or cancels a report that waits on its review: the project lead's report on
    /// the builder's own task, which stays In review when it reports the work failed, or a report
    /// whose Review run said it cannot see the work (`cannot_see`), which the builder then reviews
    /// itself. Approving lands what the task holds, if anything, and the task is Done once it has
    /// landed; cancelling closes it Cancelled with the reason, and for a task an agent delegated
    /// tells that agent at once. A task whose report waits on anyone else's review, or that is
    /// not In review with review requested, is `wrong_state`; a cancel with no reason is
    /// `rejected`.
    ReviewReport, "tasks.review", ReviewReport => Done, [NotFound, WrongState, Rejected];

    /// The builder answers a Review run that said it cannot see the work it reviews: the same
    /// Review run gets a new input saying the builder fixed what it could not see, with the
    /// builder's `note` if any, and goes on to its verdict. The other answer is `tasks.review`,
    /// where the builder decides the task itself. A task with no Review run waiting on the
    /// builder is `wrong_state`.
    LookAgain, "tasks.look_again", LookAgain => Done, [NotFound, WrongState];

    /// How many of the project's tasks stood in each status at the end of each bucket of a
    /// range back from now (`24h`, `7d`, `30d` or `all`, from the project's first event), oldest
    /// bucket first: what the Tasks view's chart draws. Worked out by replaying the log, so
    /// nothing of it is stored; a status is the one every interface shows: Open,
    /// Pending, In progress, In review, Done or Cancelled at the bucket's end. Only the tasks `filter`
    /// passes then are counted: the Tasks view's filter, as the `task` tool's `search` reads it, so a status
    /// filter keeps the tasks in those statuses at each bucket's end. The bucket follows
    /// the range when `bucket_ms` is left out: an hour for a day, six hours for a week, a day for
    /// a month, and for all of it the smallest of a minute, five, fifteen, an hour, six hours, a
    /// day, a week or thirty days that keeps it to sixty buckets. More than 400 buckets is
    /// `rejected`.
    ReadTaskSeries, "tasks.series", ReadTaskSeries => x100_core::task_history::Series, [NotFound, Rejected];

    /// When each of the project's tasks was opened, first started, last reported and finished,
    /// in opening order, worked out by replaying the log: what the Tasks view's timeline lays
    /// out, and the daemon's time as it answered. A time the task has not reached is null, and
    /// `finished` is null again once a finished task is reopened.
    ReadTaskTimes, "tasks.times", ReadTaskTimes => TaskTimesList, [NotFound];

    /// The project's tasks over time, read from the task events in its log: for each hour or day
    /// (UTC) of the range, how many tasks were opened, done (at a task's first merge, once) and
    /// cancelled, how many reflections closed (never in done), and how many tasks were open at
    /// the bucket's end, with totals. It counts the tasks the Tasks view's filter passes at each
    /// bucket's end, as `tasks.series` does. The range is widened to whole buckets and defaults
    /// to the project's whole life in days. A range that ends before it starts, or of more than
    /// 10,000 buckets, is `invalid_params`. The CLI and the builder's MCP server show this answer.
    TaskThroughput, "tasks.throughput", TaskThroughput => x100_core::task_history::throughput::Throughput, [NotFound, Rejected];

    /// Uploads a file's bytes (base64 in `data`) and records it. Returns the file with its hash, to
    /// attach to a message or a task.
    UploadFile, "files.upload", UploadFile => FileUploaded, [NotFound, TooLarge];

    /// A phone sends an image in parts, since one message to the gateway holds at most 64 KiB. Each
    /// part names the image's whole `size` and the `offset` its bytes (base64 in `data`) start at.
    /// The parts come in order on one connection, which holds one image at a time, and a part at
    /// offset 0 starts again. The last part records the file and returns it, to attach to a message;
    /// the others return null. `too_large` over the 5 MiB an agent can read, `wrong_state` for a part
    /// that does not follow the one before it, and `rejected` for bytes that are not a PNG, JPEG, GIF
    /// or WebP image. Only on the gateway.
    UploadImagePart, "files.upload_image_part", UploadImagePart => ImagePartTaken, [NotFound, TooLarge, WrongState, Rejected, InvalidParams];

    /// Reads a file's bytes.
    ReadFile, "files.read", ReadFile => FileContent, [NotFound];

    /// Reads a file of the project's repository by path: at main's head (`from` is `main`), or
    /// in an agent's worktree as it is now (`worktree` with the agent), the one of its latest run
    /// when that run has one. An exact run origin (`run` with agent and run ids) selects that run's
    /// worktree or the shared agent worktree for a run without its own branch. An initial read of
    /// a file missing from that worktree looks at main's head. Further pages use the source named
    /// in the answer. The path is
    /// relative to the repository or the worktree; `..`, a
    /// link that leaves it, and a path that is or sits in a credential location (`.env` files,
    /// private keys, `.git`, and the credential paths the sandbox hides) are `rejected`, the last
    /// saying "x100 does not show credential files". The answer has the size, a kind and media
    /// type sniffed from the bytes and the name, and the bytes from `offset` up to the kind's
    /// cap: 2 MB a page for text, Markdown, CSV, TSV and HTML, cut at a line's end, 25 MB for an
    /// image, 50 MB for a PDF, none for any other kind; `cut` says more follows. Uploaded files
    /// are read by id with `files.read`.
    ReadPath, "files.read_path", ReadPath => PathContent, [NotFound, Rejected];

    /// Which of some paths named in text are files of the project, in one call: each a path
    /// relative to the repository or absolute inside the project's folder or one of its
    /// worktrees. A relative path is looked for in `from`'s worktree first, at main's head
    /// next, and then in the project lead's worktree. Each answer is the path relative to where
    /// it was found, or null. An exact run origin confines the search to its worktree and main.
    /// An absolute path in that run's swept worktree can still resolve to its repository-relative
    /// path at main's head. With `readable: true`, used for automatic previews, only the requested
    /// worktree and main are searched. Each match is checked for project boundaries and credential
    /// locations, and a safe symlink resolves to its target. No file contents are returned.
    FindPaths, "files.find", FindPaths => FoundPaths, [NotFound];

    /// Lists one folder of the project's repository: at main's head, or in an agent's or an exact
    /// run's worktree as it is now. `path` is relative, and empty for the top folder. The answer
    /// names the source it was read from, so a file picked from it is read there with
    /// `files.read_path`. Folders come first, then files, links and submodules, each by name, and
    /// `cut` says the folder holds more than the 2,000 entries listed. Git's own folder, and x100's
    /// in the top folder, are left out. Credential files and folders are left out too, and
    /// `withheld` counts them. A missing folder is `not_found`, and nothing else is read in its
    /// place. `..`, a link that leaves the source and a credential folder are `rejected`.
    ListFolder, "files.list", ListFolder => Folder, [NotFound, Rejected];

    /// The commits main's head reaches, newest first, 50 at a time from `skip`. Without `head` the
    /// first page is read at main's head now, and the answer names it. Later pages send that `head`
    /// back, so they continue the same list when main moves. `head` is a full commit id main
    /// reaches. A branch, a tag, a short id or an expression is `rejected`, and a commit main does
    /// not reach is `not_found`. A subject is cut at 300 characters. Nothing in the repository
    /// changes.
    ReadHistory, "git.history", ReadHistory => History, [NotFound, Rejected];

    /// One commit a branch or checkpoint of the project reaches, an agent's or its skills'
    /// repository included, with its message and a page of what it changed: against its
    /// first parent, or against nothing for a first commit, whose `base` is null. `commit` is
    /// a full commit id. A branch, a tag, a short id or an expression is `rejected`, and a commit
    /// no ref reaches is `not_found`. `changed` and `files` hold the files on this page and
    /// `total` counts every page. Pages, binary, generated and oversized files are as in
    /// `merges.diff`. A file that is or was at a credential path is named with the body
    /// `credentials`, and its lines are never read. A message is cut at 16,384 characters.
    ReadCommit, "git.commit", ReadCommit => CommitDiff, [NotFound, Rejected];

    /// The full ids of commits that text names by 7 to 64 lowercase hex digits. Each answer is the
    /// one commit that name begins and a branch or checkpoint of the project reaches, or null.
    FindCommits, "git.find_commits", FindCommits => FoundCommits, [NotFound];

    /// Removes a file to save space. The removal is logged. With `unless_used`, a file that a message, a
    /// task, a comment or evidence names is `wrong_state` and stays. The stored bytes go when no other
    /// file has the same.
    RemoveFile, "files.remove", RemoveFile => Done, [NotFound, WrongState];

    /// Cancels a scheduled job. A job that has fired, or was cancelled, is `wrong_state`.
    CancelJob, "jobs.cancel", CancelJob => Done, [NotFound, WrongState];

    /// Approves or denies a held action, and returns once what it calls for is done: on Approve a
    /// held tool call is carried out (a deploy is started, and its result reaches the agent when it
    /// is done), a held merge's approval is recorded as of the change it was held with and it lands
    /// (or, when what it goes into moved meanwhile, it is made again, and lands once its check
    /// passes only if it carries the same change, and is held for review again if not), and a held
    /// command or request out is allowed once, for the agent's next try; on Deny nothing runs, and
    /// a held merge is sent back as by `merges.send_back` with no note. Either way the agent is
    /// told through its inbox. An action that is not held is `wrong_state`; a merge whose change
    /// cannot be read from the repository is `rejected`, and stays held.
    DecideAction, "actions.decide", DecideAction => Done, [NotFound, WrongState, Rejected];

    /// Sends a builder message through the agent's inbox. Optional `pick` sets that agent's model or effort at its next routing decision. Omit to keep it or send `{}` for Auto.
    /// A pick for the project lead (use `chat.send`), `fix_subagents` or a pick incompatible with Fix subagents, the allowed providers, task or effort range is `rejected` with the message.
    SteerAgent, "agents.steer", SteerAgent => Done, [NotFound, Rejected];

    /// What has been delivered to an agent and not yet handled. Among the items, `turn_failed`
    /// tells an agent that a turn of its own failed after its connection started, with the connection's
    /// failure in the daemon's own words and the items that turn held, which wait again; and
    /// `could_not_start` tells a delegator that a connection for the agent it gave a task could not
    /// start, with the failure; and `stuck` is the watchdog's word to an agent about work under it
    /// stuck past the daemon's thresholds, each piece with since when, most urgent first.
    ReadInbox, "agents.inbox", ReadInbox => Inbox, [NotFound];

    /// The agent's wait on its inbox, if it has one, with its deadline.
    ReadWaits, "agents.waits", ReadWaits => Waits, [NotFound];

    /// Stops an agent's running turn now, keeping its connection. What the turn was given waits for
    /// its next turn. `wrong_state` when no turn of the agent's is running.
    InterruptTurn, "agents.interrupt_turn", InterruptTurn => Done, [NotFound, WrongState];

    /// Skills with their text, origin, revision and shadowing: resolved for a project, or one scope's.
    ListSkills, "skills.list", ListSkills => Skills, [NotFound, Rejected];

    /// One skill by name, resolved for a project or read from one scope.
    ReadSkill, "skills.read", ReadSkill => SkillInfo, [NotFound, Rejected];

    /// Writes a skill, new or changed, to the library or a project override as the builder, guarded by base_revision.
    WriteSkill, "skills.write", WriteSkill => SkillWritten, [NotFound, Rejected, WrongState];

    /// The gateway that paired phones connect to: its settings, whether it listens, why not if it
    /// does not, its certificate's fingerprint and how many paired phones are connected.
    GetGateway, "gateway.status", GetGateway => GatewayState, [];

    /// Turns the gateway on or off and sets where it listens. A field left out keeps its value, and
    /// an empty `advertise` clears it. Turning it on needs an IPv4 address that is not `0.0.0.0`,
    /// and `rejected` says so. Turning it off closes every phone connection.
    SetGateway, "gateway.set", SetGateway => GatewayState, [Rejected];

    /// Makes a one-time pairing secret, which lasts two minutes and replaces any made before, and
    /// the `x100://pair` address a phone scans. `wrong_state` while the gateway is not listening.
    PairGateway, "gateway.pair", PairGateway => PairingOffer, [WrongState];

    /// A phone pairs its key with the one-time secret. It is the first request of its connection to
    /// the gateway, and is `invalid_request` anywhere else. A secret that is wrong, used or expired
    /// is `not_found`.
    RedeemPairing, "pair.redeem", RedeemPairing => Done, [NotFound, InvalidRequest];

    /// A phone asks for the challenge it signs to sign in. The answer is the same whether or not the
    /// key is paired. Only on the gateway.
    ChallengeRequest, "auth.challenge", ChallengeRequest => ChallengeIssued, [InvalidRequest];

    /// A phone signs in with its signature of the challenge. A key that is not paired, a signature
    /// that does not verify and a challenge used already are all `not_found`. Only on the gateway.
    ProveChallenge, "auth.prove", ProveChallenge => Done, [NotFound, InvalidRequest];

    /// The paired phones.
    ListDevices, "devices.list", ListDevices => DeviceList, [];

    /// Unpairs a phone and closes its connections, here and on every linked computer.
    /// `still_accepted_on` names the linked computers that have not confirmed it within a few
    /// seconds. Such a computer may let the phone in until it next reaches this one.
    RevokeDevice, "devices.revoke", RevokeDevice => RevokedDevice, [NotFound];

    /// This computer's name and the computers linked to it, with the gateway address and
    /// certificate fingerprint of each. A paired phone may read it: its key is known on every
    /// linked computer, so it can connect to each of them directly.
    ListComputers, "computers.list", ListComputers => ComputerList, [];

    /// Makes a code that links one other computer, once, for 2 minutes. `wrong_state` while the
    /// gateway is not listening.
    InviteComputer, "computers.invite", InviteComputer => PairingOffer, [WrongState];

    /// Links this computer to the one that made the code. Both must have their gateway on and
    /// reach each other. `rejected` says which side could not be reached.
    LinkComputer, "computers.link", LinkComputer => ComputerInfo, [WrongState, InvalidRequest, Rejected];

    /// Ends a link on both computers. The other one hears of it when it is next reached. Phones
    /// that came from it are unpaired here.
    UnlinkComputer, "computers.unlink", UnlinkComputer => Done, [NotFound];

    /// Another computer redeems a link code. It gives its own address, which this computer calls
    /// back before it agrees. Only on the gateway, before signing in. A secret that is wrong, used
    /// or expired is `not_found`.
    JoinComputer, "computers.join", JoinComputer => ComputerJoined, [NotFound, InvalidRequest, Rejected];

    /// What a linked computer may know: this one's name, its paired and revoked phones, and the
    /// agents of its projects that can be written to. A phone is
    /// revoked by its key, whatever id it has here, unless it was paired later than `at`. The
    /// caller may name phones it has just revoked: they are unpaired here first, and `refuses`
    /// confirms each. Only for a linked computer.
    ReadComputer, "computers.read", ReadComputer => ComputerView, [Rejected];

    /// Gives a message from an agent of the linked computer to an agent here. The same message sent
    /// again is taken once. `rejected` when the agent is not here or has finished. Only for a linked
    /// computer.
    DeliverMessage, "computers.deliver", OutsideMessage => Done, [Rejected];

    /// Ends the link from the other side. Only for a linked computer.
    LeaveComputer, "computers.leave", LeaveComputer => Done, [Rejected];
}

macro_rules! notices {
    ($(
        $(#[doc = $doc:literal])+
        $variant:ident, $name:literal, $body:ty;
    )*) => {
        #[allow(clippy::large_enum_variant)]
        #[derive(Debug, Clone, PartialEq)]
        pub enum Notice {
            $($variant($body),)*
        }

        pub const NOTICES: &[(&str, &str)] = &[$(($name, concat!($($doc, "\n"),+))),*];

        impl Notice {
            pub fn method(&self) -> &'static str {
                match self {
                    $(Notice::$variant(_) => $name,)*
                }
            }

            pub fn params(&self) -> Value {
                match self {
                    $(Notice::$variant(p) => serde_json::to_value(p).expect("notice serialises"),)*
                }
            }

            pub fn parse(method: &str, params: Value) -> Result<Notice, RpcError> {
                match method {
                    $($name => serde_json::from_value(params)
                        .map(Notice::$variant)
                        .map_err(|e| RpcError::new(ErrorCode::InvalidParams, e.to_string())),)*
                    other => Err(RpcError::new(
                        ErrorCode::MethodNotFound,
                        format!("no notification `{other}`"),
                    )),
                }
            }
        }
    };
}

notices! {
    /// One event of the daemon's log or a project's, on an events subscription.
    Event, "events.event", EventNotice;

    /// Rows of a followed thread, on a thread subscription.
    ThreadRows, "threads.rows", ThreadNotice;

    /// One chunk of a connection's terminal, on a terminal subscription.
    TerminalChunk, "terminal.chunk", TerminalNotice;

    /// The daemon ended a subscription itself.
    Closed, "subscription.closed", SubscriptionClosed;
}
