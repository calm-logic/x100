//! The method table. One entry per method gives its name, params type, result type and the errors
//! it can return, and the doc comment is the method's summary in `PROTOCOL.md`. The macro makes
//! [`Call`], the typed request, so a method cannot exist without all four.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{ErrorCode, RpcError};
use crate::types::*;
use crate::{EventNotice, SubscriptionClosed, TerminalNotice, ThreadNotice, TranscriptNotice};

/// Implemented by each params type: the method it is for and what comes back.
pub trait Method: Serialize + DeserializeOwned {
    const NAME: &'static str;
    type Result: Serialize + DeserializeOwned;
    const ERRORS: &'static [ErrorCode];
}

#[derive(Debug, Clone, Copy)]
pub struct MethodInfo {
    pub name: &'static str,
    pub summary: &'static str,
    /// The Rust types of the params and the result, as written in the table.
    pub params: &'static str,
    pub result: &'static str,
    pub errors: &'static [ErrorCode],
}

macro_rules! methods {
    ($(
        $(#[doc = $doc:literal])+
        $variant:ident, $name:literal, $params:ty => $result:ty, [$($err:ident),*];
    )*) => {
        /// A request: the method and its params.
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

        /// Every method, in the order `PROTOCOL.md` lists them.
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

            /// Reads params for `method`: `MethodNotFound` or `InvalidParams`.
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

        /// Reads `value` as the result of `method` and writes it out again, so a caller can check
        /// that nothing in it was unknown or lost.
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
    /// snapshot. A project created later is followed from its first event.
    Subscribe, "events.subscribe", Subscribe => Subscribed, [Rejected];

    /// Ends a subscription, of events, of a transcript or of a terminal.
    Unsubscribe, "unsubscribe", Unsubscribe => Done, [UnknownSubscription];

    /// Reads a page of the daemon's log or a project's: newest first for the Log tab, or oldest
    /// first from a point.
    ReadLog, "events.read", ReadLog => LogPage, [NotFound];

    /// Reads a page of an agent's transcript, after a position.
    ReadTranscript, "transcript.read", ReadTranscript => TranscriptPage, [NotFound];

    /// Follows an agent's transcript: the entries after `after` are notified first, then new ones as
    /// they are written, with none missed or repeated.
    SubscribeTranscript, "transcript.subscribe", SubscribeTranscript => TranscriptSubscribed, [NotFound];

    /// Lists the threads of a project, or of one agent or task: each driver's own and each
    /// subagent's under it, with its task, model, times, state and whether its capture is partial.
    ListThreads, "threads.list", ListThreads => ThreadList, [NotFound];

    /// Searches thread passages or reads a bounded window around a typed reference.
    SearchThreads, "threads.search", SearchThreads => ThreadMatches, [NotFound];

    /// Reads a page of one thread after a cursor. The cursor holds a place in the agent's transcript
    /// and one in the project's log, which is where the gate's rulings and landings are, so a page
    /// may end between two project events. The rows come in time order, the transcript before the
    /// log where the milliseconds are equal. `more` says whether the thread held more than the page.
    ReadThread, "threads.read", ReadThread => ThreadPage, [NotFound];

    /// Follows a thread: the rows after `after` are notified first, then new ones as the
    /// transcript or the project's log gains them, with none missed or repeated. A ruling or a
    /// landing that comes after the last transcript entry is notified too.
    SubscribeThread, "threads.subscribe", SubscribeThread => ThreadSubscribed, [NotFound];

    /// Reads a page of a terminal driver's terminal, after a position.
    ReadTerminal, "terminal.read", ReadTerminal => TerminalPage, [NotFound];

    /// Follows a terminal driver's terminal: the chunks after `after` are notified first, then new
    /// ones as they are written, with none missed or repeated. A driver with no terminal is
    /// `not_found`.
    SubscribeTerminal, "terminal.subscribe", SubscribeTerminal => TerminalSubscribed, [NotFound];

    /// Sets a live terminal driver's terminal to `cols` by `rows`, the cells a viewer's pane
    /// holds, and its program redraws itself at that size. The resize is recorded among the
    /// driver's chunks where the program's output starts to follow it, and a size the terminal
    /// has already records nothing. It is the only thing a viewer sends a terminal. A driver with
    /// no terminal is `not_found`, one that has ended `wrong_state`, and a size outside 20 by 5 to
    /// 1000 by 500 `rejected`.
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

    /// Sets the most live drivers a machine may run.
    SetMachineCap, "machines.set_cap", SetMachineCap => Done, [NotFound];

    /// The machine's free memory and disk now, and its live drivers. A client polls it while it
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

    /// Lists projects with the sidebar's line for each.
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

    /// Archives or unarchives a project in the sidebar.
    ArchiveProject, "projects.archive", ArchiveProject => Done, [NotFound];

    /// Permanently deletes a project and its local x100 data (event log, specs, files, agentic
    /// memory, worktrees, and project-scoped credentials). Remote Homebox infrastructure and the
    /// remote GitHub repository are preserved unless explicitly requested.
    DeleteProject, "projects.delete", DeleteProject => Done, [NotFound, WrongState, Rejected, Unavailable];

    /// Changes a project setting: Ask me about, the total budget, whether a
    /// harness and model are allowed, which merges wait for the builder's review, or the check
    /// command that must pass before a merge, with which merges it gates, or the command run
    /// after x100 merges into main (`rejected` if either fails its checks). Turning one off hands
    /// the work of drivers using it on. The
    /// Homebox link is changed with `projects.link_homebox` and `.unlink_homebox`, and the
    /// repository is x100's to record: each is `rejected` here.
    ChangeProjectSetting, "projects.set", ChangeProjectSetting => Done, [NotFound, Rejected];

    /// Sets an environment's HTTP capability by vault reference, or removes it with `null`.
    SetEnvironmentHttp, "environments.set_http", SetEnvironmentHttp => Done, [NotFound, WrongState, Rejected];

    /// Records that the builder checked the upstream outcome of an unknown write.
    ReconcileEnvironmentHttp, "environments.reconcile_http", ReconcileEnvironmentHttp => Done, [NotFound, WrongState];

    /// Sets the project's objective, changes it, or clears it with `null`: a command the daemon
    /// runs as the builder, outside every sandbox, on a copy of the project's main branch at the
    /// end of each round, which prints its score as the last line of its output. Setting one
    /// opens a round when none is going and gives the project lead a task for it; a change to an open
    /// round's objective holds from the next round. Clearing it drops an open round. Before the
    /// project is set up, and while a round is being scored, it is `wrong_state`; an objective
    /// that fails its checks, or whose round budget is more than the project's, is `rejected`.
    SetObjective, "projects.set_objective", SetObjective => Done, [NotFound, WrongState, Rejected];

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

    /// The builder pauses a project: no turn starts and no driver is started until it is resumed,
    /// and the jobs that would start one wait. A turn already running is left to end. Refused if
    /// it is paused already.
    PauseProject, "projects.pause", PauseProject => Done, [NotFound, WrongState];

    /// The builder resumes a paused project. The same agents carry on with the same tasks, and
    /// the deadlines that fell in the pause move later by its length.
    ResumeProject, "projects.resume", ResumeProject => Done, [NotFound, WrongState];

    /// The builder stops a task with its whole branch of the tree, or an agent with every task it
    /// holds. Every driver working under it ends at once, its work stays on its branch and in its
    /// worktree, and the task's delegator is told. Answered once those drivers have ended.
    StopWork, "projects.stop", StopWork => Done, [NotFound, WrongState];

    /// The builder starts stopped work again: the same agents carry on with the same tasks.
    StartWorkAgain, "projects.start_again", StartWorkAgain => Done, [NotFound, WrongState];

    /// The builder stops everything: every project is paused and every driver ends at once.
    /// Resuming a project starts its work again. Answered once every driver has ended.
    StopEverything, "daemon.stop_everything", StopEverything => Done, [];

    /// Sends a message to the project lead, with files already uploaded attached. The builder talks to no
    /// one else. A message opens no task: the project lead answers it in the chat, adds it to work under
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
    /// left out, it is off. A model no allowed harness offers is `rejected`.
    SendChat, "chat.send", SendChat => ChatSent, [NotFound, Rejected];

    /// The builder takes back a path given to the project's agents, named as the grant names it.
    /// Answered once every driver of the project that might see it has ended, a turn under way
    /// too, and every sandbox that showed it is gone; each agent goes on in a new one. A path not
    /// granted is `not_found`.
    RevokeAccess, "projects.revoke_access", RevokeAccess => Done, [NotFound];

    /// Comments on a task at any level (evidence shares its task's thread), a specific spec item
    /// (`spec:<brd|prd|add>:<item>`), or an uploaded file. The agent that owns it (the project lead for
    /// spec items) is woken to act on the comment and answer in the same thread. With `at`, the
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

    /// Creates a document for first-class specifications.
    CreateSpecDocument, "specs.create_document", CreateSpecDocument => x100_core::spec::SpecDocument, [NotFound, WrongState, Rejected];

    /// Writes a first specification revision as the builder.
    CreateSpecification, "specs.create", CreateSpecification => x100_core::spec::Specification, [NotFound, WrongState, Rejected];

    /// Patches a specification and writes a revision as the builder.
    UpdateSpecification, "specs.update", UpdateSpecification => x100_core::spec::Specification, [NotFound, WrongState, Rejected];

    /// Creates raised tasks in order. The request id identifies a creation across retries.
    CreateTasks, "tasks.create", CreateTasks => Vec<TaskEditResult>, [NotFound, WrongState, Rejected];

    /// The builder sets or changes a task's size, 1 to 5, and says why: the change is an event
    /// by the builder and shows in the task's timeline. A size outside 1 to 5 is
    /// `invalid_params`; an empty reason, or the size the task already has, is `rejected`; a task
    /// that is Done or Discarded is `wrong_state`. The agents change a size with their
    /// `set_task_size` tool, and only a task's delegator may.
    ChangeTaskSize, "tasks.set_size", ChangeTaskSize => Done, [NotFound, WrongState, Rejected];

    /// The builder approves or cancels a report that waits on its review: the project lead's report on
    /// the builder's own task, which stays In review when it reports the work failed. Approving
    /// lands what the task holds, if anything, and the task is Done once it has landed;
    /// cancelling closes it Cancelled with the reason. A task whose report waits on anyone else's
    /// review, or that is not In review with review requested, is `wrong_state`; a cancel with
    /// no reason is `rejected`.
    ReviewReport, "tasks.review", ReviewReport => Done, [NotFound, WrongState, Rejected];

    /// How many of the project's tasks stood in each status at the end of each bucket of a
    /// range back from now (`24h`, `7d`, `30d` or `all`, from the project's first event), oldest
    /// bucket first: what the Tasks view's chart draws. Worked out by replaying the log, so
    /// nothing of it is stored; a status is the one every interface shows: Open,
    /// Pending, In progress, In review, Done or Cancelled at the bucket's end. Only the tasks `filter`
    /// passes then are counted: the Tasks view's filter, as `search_tasks` reads it, so a status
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

    /// Reads a file's bytes.
    ReadFile, "files.read", ReadFile => FileContent, [NotFound];

    /// Removes a file to save space. The removal is logged.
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

    /// Sets a lead's budget. All leads' budgets together may not pass the project's total.
    SetLeadBudget, "agents.set_budget", SetLeadBudget => Done, [NotFound, Rejected];

    /// Sets an agent's effort range. A driver outside the new range is handed on.
    SetEffortRange, "agents.set_effort", SetEffortRange => Done, [NotFound, Rejected];

    /// Sets how an agent looks: the outline of its face and its colour. A retired agent is
    /// `wrong_state`.
    SetAppearance, "agents.set_appearance", SetAppearance => Done, [NotFound, WrongState];

    /// Reverts a change to the team from its history, named by the event that made it. The
    /// change that undoes it is worked out from the log and applied as one event, and the project lead
    /// is told. A change the team has moved on from, because an agent it touched is at work,
    /// has moved or has had its charter rewritten since, or one already reverted, is
    /// `wrong_state` with why. The first team is not reverted.
    RevertTeamChange, "team.revert", RevertTeamChange => Done, [NotFound, WrongState];

    /// Replaces the driver acting for an agent. The work hands off the way any handoff does.
    ReplaceDriver, "agents.replace_driver", ReplaceDriver => Done, [NotFound, WrongState];

    /// Sends a builder message to the named agent through its inbox. The project lead is spoken to in the
    /// project's chat, so a message to it is the same as `chat.send`.
    SteerAgent, "agents.steer", SteerAgent => Done, [NotFound, Rejected];

    /// What has been delivered to an agent and not yet handled. Among the items, `turn_failed`
    /// tells an agent that a turn of its own failed after its driver started, with the driver's
    /// failure in the daemon's own words and the items that turn held, which wait again; and
    /// `could_not_start` tells a delegator that a driver for the agent it gave a task could not
    /// start, with the failure; and `stuck` is the watchdog's word to a manager of work under it
    /// stuck past the daemon's thresholds, each piece with since when, most urgent first.
    ReadInbox, "agents.inbox", ReadInbox => Inbox, [NotFound];

    /// The agent's wait on its inbox, if it has one, with its deadline.
    ReadWaits, "agents.waits", ReadWaits => Waits, [NotFound];

    /// Stops a driver. Its work is handed to another.
    StopDriver, "drivers.stop", StopDriver => Done, [NotFound, WrongState];

    /// Stops an agent's running turn now, keeping its driver. What the turn was given waits for
    /// its next turn. `wrong_state` when no turn of the agent's is running.
    InterruptTurn, "agents.interrupt_turn", InterruptTurn => Done, [NotFound, WrongState];

    /// The start pack a driver was given.
    ReadStartPack, "drivers.start_pack", ReadStartPack => StartPack, [NotFound];

    /// An agent's memory in its two tiers: its long-term notes with their text, and the entries of its
    /// scratchpad that have not expired.
    ListMemories, "memories.list", ListMemories => Memories, [NotFound];

    /// Skills with their text: shared ones, or one scope's.
    ListSkills, "skills.list", ListSkills => Skills, [NotFound];

    /// Writes a skill, new or changed, to the main branch as the builder. It is a git commit and
    /// an event, and agents started after it load the new text.
    WriteSkill, "skills.write", WriteSkill => SkillWritten, [NotFound, Rejected, WrongState];

}

macro_rules! notices {
    ($(
        $(#[doc = $doc:literal])+
        $variant:ident, $name:literal, $body:ty;
    )*) => {
        /// A message the daemon sends without being asked.
        // `Event` is the hot-path notification carrying every streamed log event; boxing it to
        // shrink the rarely sent `Closed` variant would add a heap allocation per event.
        #[allow(clippy::large_enum_variant)]
        #[derive(Debug, Clone, PartialEq)]
        pub enum Notice {
            $($variant($body),)*
        }

        /// Every notification, in the order `PROTOCOL.md` lists them.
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

    /// One entry of an agent's transcript, on a transcript subscription.
    TranscriptEntry, "transcript.entry", TranscriptNotice;

    /// Rows of a followed thread, on a thread subscription.
    ThreadRows, "threads.rows", ThreadNotice;

    /// One chunk of a driver's terminal, on a terminal subscription.
    TerminalChunk, "terminal.chunk", TerminalNotice;

    /// The daemon ended a subscription itself.
    Closed, "subscription.closed", SubscriptionClosed;
}
