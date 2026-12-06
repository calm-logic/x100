//! The JSON schema of each tool's arguments: the serde form of its [`ToolCall`] variant, which is
//! what the arguments are parsed as. Core's types carry no schema of their own, so each argument
//! type has one builder here, and the tests hold every tool's schema to serde with a sample of
//! every variant, so the two cannot drift apart unnoticed.
//!
//! Plain JSON Schema with no references, since harnesses hand the schema to models in their own
//! ways and not all of them follow `$ref`.

use serde::Serialize;
use serde_json::{Map, Value, json};
use x100_core::access::Access;
use x100_core::capacity::Priority;
use x100_core::effort::Effort;
use x100_core::environment::EnvironmentPurpose;
use x100_core::id::{
    AgentId, CodebaseId, CommentId, EnvironmentId, FileId, HarnessId, JobId, MachineId, MessageId,
    SpecDocId, SpecId, TaskId,
};
use x100_core::spec::{SpecKind, SpecStatus};
use x100_core::task::Level;
use x100_core::task_search;

use super::Tool;
use proposal::proposal;

/// The schema of `tool`'s arguments, always an object, as MCP requires.
pub(crate) fn schema(tool: Tool) -> Value {
    match tool {
        Tool::Delegate => object(
            &[
                ("to", delegatee()),
                ("task", delegated()),
                ("effort", effort("The effort the task needs.")),
            ],
            &[
                (
                    "priority",
                    one_of_values(
                        [Priority::Urgent, Priority::Normal, Priority::Later],
                        "Its place in the queue when the logins' usage or the machine runs \
                         short: urgent goes before normal, later after. Leave it out for normal.",
                    ),
                ),
                ("size", size()),
                (
                    "models",
                    array(
                        model_choice(),
                        "The models and efforts to run the task on, in the order to try them, \
                         one per harness you want used, from ALLOWED HARNESSES & MODELS. The \
                         task runs on the first that can, and moves down the list when one runs \
                         out or fails. With no eligible entry, the daemon tries the task's \
                         preferred tier first and chooses by price within each tier.",
                    ),
                ),
                (
                    "fresh",
                    json!({
                        "type": "boolean",
                        "description": "Start the assignee in a fresh conversation. Left out, \
                         an assignee still warm from its last task carries that conversation \
                         on, which keeps what it learned and its prompt cache.",
                    }),
                ),
            ],
        ),
        Tool::Review => object(
            &[
                (
                    "task",
                    id(TaskId::PREFIX, "A task you delegated that is reported."),
                ),
                ("verdict", verdict()),
            ],
            &[],
        ),
        Tool::Report => object(
            &[
                ("task", id(TaskId::PREFIX, "The task you were given.")),
                ("outcome", agent_outcome()),
                (
                    "summary",
                    text("What was done, for whoever delegated the task."),
                ),
            ],
            &[
                (
                    "no_evidence",
                    text(
                        "Only when completed work that changed pages cannot be recorded: why, in a \
                         sentence. Whoever reviews the task is told.",
                    ),
                ),
                (
                    "evidence",
                    array(
                        evidence_draft(),
                        "Optional evidence items created and linked to a comment on this task \
                         atomically with the report.",
                    ),
                ),
                (
                    "coverage",
                    array(
                        covered(),
                        "For completed work: each requirement of the ask as you break it down, \
                         and every spec item the task links, with whether it is met, how you \
                         checked it and what shows it.",
                    ),
                ),
            ],
        ),
        Tool::ReadMergeRequest => object(
            &[(
                "task",
                id(TaskId::PREFIX, "A task you delegated, or one under it."),
            )],
            &[
                ("page", count("The page to read, from 0.")),
                (
                    "file",
                    text("A path in the repository, to read that file at the commit instead."),
                ),
            ],
        ),
        Tool::Message => object(
            &[
                ("to", recipient()),
                ("body", text("The message.")),
                ("attachments", files()),
            ],
            &[
                (
                    "in_reply_to",
                    id(MessageId::PREFIX, "The message this answers, if any."),
                ),
                (
                    "question",
                    object(
                        &[
                            ("header", text("A short decision header.")),
                            (
                                "options",
                                json!({"type":"array", "minItems":2, "maxItems":4,
                        "items": object(&[
                            ("label", text("Short answer label.")),
                            ("description", text("One line explaining the effect or cost.")),
                        ], &[("recommended", json!({"type":"boolean"}))])}),
                            ),
                        ],
                        &[],
                    ),
                ),
            ],
        ),
        Tool::Wait => object(
            &[
                (
                    "task",
                    id(TaskId::PREFIX, "The task you hold and are waiting in."),
                ),
                ("progress", progress()),
            ],
            &[
                (
                    "deadline",
                    timestamp("When to give up waiting. Leave it out for the daemon's default."),
                ),
                ("observe", observed()),
            ],
        ),
        Tool::Schedule => object(&[("when", schedule()), ("does", job_request())], &[]),
        Tool::CancelJob => object(&[("job", id(JobId::PREFIX, "A job you scheduled."))], &[]),
        Tool::SearchTasks => object(
            &[],
            &[
                (
                    "query",
                    text(
                        "Words that must all appear, ignoring case, in a task's number, id, \
                         title, ask (its description), comments or linked specs.",
                    ),
                ),
                (
                    "status",
                    array(
                        task_status(),
                        "Only tasks in these states. `in_progress` is a task its assignee is on \
                         now; `assigned` is one in progress that nobody is on now. Leave it out \
                         for every state, discarded tasks included.",
                    ),
                ),
                (
                    "assignee",
                    array(
                        json!({ "type": "string" }),
                        "Only tasks assigned to one of these agents, each by its id or its role.",
                    ),
                ),
                (
                    "parent",
                    text("Only tasks directly under this task, by its id or number (T-004)."),
                ),
                (
                    "under",
                    text("Only tasks anywhere under this task, by its id or number (T-004)."),
                ),
                (
                    "spec",
                    text(
                        "Only tasks serving this specification: its id, its code (PRD-105), or \
                         a heading or line item a task links to.",
                    ),
                ),
                (
                    "priority",
                    array(
                        one_of_values(
                            [Priority::Urgent, Priority::Normal, Priority::Later],
                            "A priority.",
                        ),
                        "Only tasks with one of these priorities.",
                    ),
                ),
                (
                    "size",
                    array(
                        size(),
                        "Only tasks of one of these sizes. A task nobody sized never matches.",
                    ),
                ),
                (
                    "level",
                    array(
                        one_of_values([Level::Epic, Level::Story, Level::Task], "A level."),
                        "Only tasks at one of these levels of the tree: an epic at the top, a \
                         story under it, a task below.",
                    ),
                ),
                (
                    "opened_after",
                    timestamp("Only tasks opened at or after this time."),
                ),
                (
                    "opened_before",
                    timestamp("Only tasks opened before this time."),
                ),
                (
                    "limit",
                    count("How many matches, at most. Twenty if left out; at most 100."),
                ),
            ],
        ),
        Tool::ReadTask => object(
            &[("task", text("The task's id (tsk_...) or number (T-004)."))],
            &[],
        ),
        Tool::SetTaskSize => object(
            &[
                (
                    "task",
                    id(
                        TaskId::PREFIX,
                        "A task you delegated, or raised and have not handed out.",
                    ),
                ),
                ("size", size()),
                (
                    "why",
                    text("Why the size changes, for the task's timeline."),
                ),
            ],
            &[],
        ),
        Tool::CancelTask => object(
            &[
                ("task", id(TaskId::PREFIX, "The task id.")),
                (
                    "reason",
                    text("Why it is cancelled: declined, duplicate of T-x, superseded."),
                ),
            ],
            &[],
        ),
        Tool::ReassignTask => object(
            &[
                ("task", id(TaskId::PREFIX, "The task id.")),
                ("to", id(AgentId::PREFIX, "The agent to give it to.")),
            ],
            &[],
        ),
        Tool::RaiseTask => object(
            &[
                ("title", text("A short title.")),
                ("ask", text("What the task asks for.")),
                ("attachments", files()),
            ],
            &[
                ("size", size()),
                (
                    "part",
                    text("The part of the project it belongs to, if any."),
                ),
                (
                    "parent",
                    id(
                        TaskId::PREFIX,
                        "The task it belongs to, such as the epic or story a bug is in. Leave it \
                         out only for the project lead's new work at the top of the tree.",
                    ),
                ),
                ("serves", spec_part()),
                (
                    "spec_links",
                    spec_links(
                        "One or more spec sections or line items this task serves, across BRD, \
                         PRD and ADD. Combined with `serves` if both are given.",
                    ),
                ),
                (
                    "spec_ids",
                    array(
                        text(
                            "A first-class specification this task serves, by its id (`spc_...`) or its code (such as `PRD-105`).",
                        ),
                        "First-class specification ids this task serves.",
                    ),
                ),
                (
                    "codebases",
                    array(
                        id(CodebaseId::PREFIX, "A codebase this task touches."),
                        "Codebases this task touches. Leave empty for the primary codebase.",
                    ),
                ),
            ],
        ),
        Tool::StartTask => object(
            &[(
                "task",
                id(
                    TaskId::PREFIX,
                    "A Pending task assigned to you; for the project lead, also a planned task at the \
                     top of the tree, or one under finished work.",
                ),
            )],
            &[],
        ),
        Tool::Comment => object(
            &[
                (
                    "on",
                    json!({
                        "type": "string",
                        "pattern": format!(
                            "^({}|{}|{})_[0-9A-HJKMNP-TV-Z]{{26}}$|^spec:(brd|prd|add):.+$",
                            TaskId::PREFIX,
                            FileId::PREFIX,
                            SpecId::PREFIX
                        ),
                        "description": "What the comment is on: a task id (`tsk_...`, evidence \
                                        files share their task's thread), a first-class \
                                        specification id (`spc_...`), or a legacy spec item \
                                        (`spec:<brd|prd|add>:<item>`).",
                    }),
                ),
                (
                    "body",
                    text("What you say. You may @mention workers by @Role or @agt_... id."),
                ),
            ],
            &[
                (
                    "in_reply_to",
                    id(CommentId::PREFIX, "The comment in that thread you answer."),
                ),
                (
                    "mentions",
                    array(
                        id(AgentId::PREFIX, "A worker to alert about this comment."),
                        "Optional explicit list of worker ids to alert in addition to any \
                         @mentions in `body`.",
                    ),
                ),
                (
                    "evidence",
                    array(
                        evidence_draft(),
                        "Optional evidence items created and linked directly to this comment in \
                         one atomic call (task threads only).",
                    ),
                ),
                (
                    "request_review",
                    json!({
                        "type": "boolean",
                        "description": "When true on a task thread, also reports the task as \
                                        completed for review in the same atomic call so the task \
                                        owner receives one notification with comment and evidence \
                                        already attached.",
                    }),
                ),
                (
                    "no_evidence",
                    text(
                        "Only when `request_review` is true and completed work that changed pages \
                         cannot be recorded: why, in a sentence.",
                    ),
                ),
            ],
        ),
        Tool::UpdateTask => object(
            &[
                ("task", id(TaskId::PREFIX, "A task you hold.")),
                ("progress", progress()),
            ],
            &[
                (
                    "effort",
                    effort("Set only if the task needs a different effort."),
                ),
                (
                    "spec_links",
                    spec_links(
                        "Replaces the spec sections or line items this task serves when provided.",
                    ),
                ),
                (
                    "spec_ids",
                    array(
                        text(
                            "A first-class specification this task serves, by its id (`spc_...`) or its code (such as `PRD-105`).",
                        ),
                        "Replaces the first-class specification ids this task serves when provided.",
                    ),
                ),
            ],
        ),
        Tool::ReadSpec => object(
            &[(
                "spec",
                one_of_values(
                    [SpecKind::Brd, SpecKind::Prd, SpecKind::Add],
                    "Which spec to read: brd, prd or add.",
                ),
            )],
            &[],
        ),
        Tool::WriteSpec => object(
            &[
                (
                    "spec",
                    one_of_values(
                        [SpecKind::Brd, SpecKind::Prd, SpecKind::Add],
                        "Which spec: brd, prd or add.",
                    ),
                ),
                (
                    "status",
                    one_of_values(
                        [SpecStatus::Draft, SpecStatus::Approved],
                        "Whether this revision is a draft or approved.",
                    ),
                ),
                ("body", text("The whole document, in Markdown.")),
            ],
            &[],
        ),
        Tool::ReadFile => object(&[("file", id("fil", "The file to read."))], &[]),
        Tool::AddFile => object(
            &[
                ("name", text("The file's name.")),
                ("media_type", text("Its media type, such as image/png.")),
                ("size", count("Its size in bytes.")),
                ("hash", text("The content hash it is stored under.")),
            ],
            &[],
        ),
        Tool::SetPreview => object(&[("url", text("The address to preview."))], &[]),
        Tool::LoadSkill => object(&[("skill", skill_ref())], &[]),
        Tool::StartProcess => object(
            &[
                ("name", text("A name for the process, unique among yours.")),
                ("command", text("The shell command to run.")),
            ],
            &[(
                "port",
                json!({
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 65535,
                    "description": "For a server the builder should reach: the port it listens \
                         on in your sandbox. Leave it out for anything else.",
                }),
            )],
        ),
        Tool::StopProcess => object(&[("name", text("The process's name."))], &[]),
        Tool::RecordEvidence => object(
            &[
                (
                    "task",
                    id(TaskId::PREFIX, "The task you hold whose work it shows."),
                ),
                ("target", evidence_target()),
                (
                    "steps",
                    array(
                        evidence_step(),
                        "What to do on the page, in order, each followed by a frame.",
                    ),
                ),
            ],
            &[],
        ),
        Tool::Remember => object(
            &[
                ("note", text("The note's name.")),
                ("body", text("The note, in Markdown.")),
            ],
            &[(
                "sources",
                array(
                    count("An event's number in the log, as `search_log` shows it."),
                    "The log events the note was drawn from.",
                ),
            )],
        ),
        Tool::ScratchWrite => object(
            &[(
                "text",
                text("The entry: one fact or map, at most 1000 characters."),
            )],
            &[(
                "ttl_hours",
                count("How long it lasts, in hours from now: 168 if left out, at most 720."),
            )],
        ),
        Tool::ScratchUpdate => object(
            &[("entry", count("The entry's number."))],
            &[
                ("text", text("The entry's new text.")),
                (
                    "ttl_hours",
                    count("How long it lasts from now, in hours: at most 720."),
                ),
            ],
        ),
        Tool::ScratchPrune => object(
            &[(
                "entries",
                array(count("An entry's number."), "The entries to take out."),
            )],
            &[(
                "agent",
                id(
                    AgentId::PREFIX,
                    "A direct report whose scratchpad it is; yours if left out.",
                ),
            )],
        ),
        Tool::Promote => object(
            &[
                (
                    "agent",
                    id(AgentId::PREFIX, "The direct report whose entry it is."),
                ),
                ("entry", count("The entry's number.")),
                (
                    "note",
                    text("The long-term note's name, which a note of that name is replaced by."),
                ),
            ],
            &[(
                "prune",
                json!({ "type": "boolean", "description": "Take the entry out of the scratchpad afterwards." }),
            )],
        ),
        Tool::ReadNote => object(
            &[("note", text("The note's name, as the index lists it."))],
            &[],
        ),
        Tool::SearchNotes => object(&[("query", text("Words to find in your notes."))], &[]),
        Tool::SearchLog => object(
            &[("query", text("Words that must all appear in an event."))],
            &[(
                "limit",
                count("How many matches, at most. Ten if left out."),
            )],
        ),
        Tool::Thread => object(
            &[],
            &[
                (
                    "query",
                    json!({"type":"string","description":"Full-text words."}),
                ),
                (
                    "thread_kind",
                    json!({"type":"string","description":"agent, lead, task or spec."}),
                ),
                (
                    "kind",
                    json!({"type":"string","description":"message, thinking, tool or subagent."}),
                ),
                (
                    "thread",
                    json!({"type":"string","description":"A returned thread id."}),
                ),
                ("agent", json!({"type":"string","description":"Agent id."})),
                ("role", json!({"type":"string","description":"Agent role."})),
                ("task", json!({"type":"string","description":"Task id."})),
                (
                    "task_state",
                    json!({"type":"string","description":"open, pending, in_progress, in_review, done or cancelled."}),
                ),
                (
                    "landed",
                    json!({"type":"boolean","description":"Whether task work landed."}),
                ),
                (
                    "author",
                    json!({"type":"string","description":"Author id or name."}),
                ),
                (
                    "since",
                    json!({"type":"integer","description":"Earliest UTC millisecond."}),
                ),
                (
                    "until",
                    json!({"type":"integer","description":"Latest UTC millisecond."}),
                ),
                (
                    "around",
                    json!({"type":"object","description":"A reference returned by this tool."}),
                ),
                (
                    "after",
                    json!({"type":"integer","description":"Positions after this one."}),
                ),
                (
                    "before",
                    json!({"type":"integer","description":"Positions before this one, newest first."}),
                ),
                (
                    "limit",
                    json!({"type":"integer","description":"Maximum results, up to 100."}),
                ),
            ],
        ),
        Tool::FormTeam => object(
            &[(
                "leads",
                array(
                    lead_spec(),
                    "The leads, at least one, each with its own role.",
                ),
            )],
            &[],
        ),
        Tool::SetEffort => object(
            &[
                ("agent", id(AgentId::PREFIX, "The agent.")),
                ("range", effort_range("The range its drivers may run at.")),
            ],
            &[],
        ),
        Tool::SetBudget => object(
            &[
                ("lead", id(AgentId::PREFIX, "The lead.")),
                ("budget", money("Its budget.")),
            ],
            &[],
        ),
        Tool::ReadLog => object(
            &[("from", count("The first event's place in the log."))],
            &[(
                "to",
                count("The last event's place, or leave it out for the end."),
            )],
        ),
        Tool::ReadMemories => object(&[("agent", id(AgentId::PREFIX, "The agent."))], &[]),
        Tool::ProposeChange => proposal(),
        Tool::ListIntegrations => object(&[], &[]),
        Tool::LinkProject => object(
            &[(
                "homebox_project",
                text(
                    "The Homebox project, by the name the builder used or by its repository \
                     as owner/name.",
                ),
            )],
            &[("environment", environment())],
        ),
        Tool::UpsertHomebox => object(&[], &[("environment", environment())]),
        Tool::Deploy => object(&[], &[("environment", environment())]),
        Tool::RequestAccess => object(
            &[
                (
                    "path",
                    text(
                        "The file or folder, absolute or under ~/, as the builder wrote it or as \
                         the work needs it.",
                    ),
                ),
                (
                    "access",
                    one_of_values(
                        [Access::Read, Access::ReadWrite],
                        "read to look at it only, read_write to change it too.",
                    ),
                ),
                (
                    "reason",
                    text("Why the work needs it, in a sentence the builder reads."),
                ),
            ],
            &[],
        ),
        Tool::CreateWorker => object(
            &[
                (
                    "role",
                    text(
                        "A short name for the worker's role, such as Tech, Backend, or Optimizer.",
                    ),
                ),
                ("charter", text("What this worker owns and how it works.")),
            ],
            &[
                (
                    "manager",
                    json!({
                        "type": "boolean",
                        "description": "Set true to grant this worker management authority \
                                        (creating workers, raising tasks, delegating, and \
                                        reviewing reports). Defaults to false.",
                    }),
                ),
                (
                    "effort",
                    effort_range(
                        "Effort range for this worker (project lead only; otherwise inherited).",
                    ),
                ),
                (
                    "budget",
                    money("Optional spending budget for a manager worker (project lead only)."),
                ),
                (
                    "max_concurrency",
                    json!({
                        "type": "integer",
                        "minimum": 1,
                        "description": "Maximum number of parallel tasks this worker may run at \
                                        once in separate sandboxes and branches. Defaults to 1.",
                    }),
                ),
            ],
        ),
        Tool::ListSecrets => object(&[], &[]),
        Tool::UpdateProjectSettings => object(
            &[],
            &[
                ("name", text("Updated project name.")),
                ("intent", text("Updated one-line project intent.")),
                ("preview", text("Updated preview address.")),
                (
                    "remote_repo",
                    json!({
                        "type": "boolean",
                        "description": "Enable or disable the remote GitHub repository \
                                        (auto-pull and auto-push on main). Turning it on for the \
                                        first time creates a private GitHub repository using the \
                                        connected GitHub integration. Required before deploying \
                                        to Homebox or other cloud targets.",
                    }),
                ),
            ],
        ),
        Tool::ListSpecDocs => object(&[], &[]),
        Tool::ReadSpecDoc => object(
            &[(
                "doc",
                id(SpecDocId::PREFIX, "The specification document to read."),
            )],
            &[],
        ),
        Tool::WriteSpecDoc => object(
            &[
                ("title", text("Title of the specification document.")),
                (
                    "status",
                    one_of_values(
                        [SpecStatus::Draft, SpecStatus::Approved],
                        "Whether this document is a draft or approved.",
                    ),
                ),
            ],
            &[
                (
                    "id",
                    id(
                        SpecDocId::PREFIX,
                        "Existing document id to update. Leave out to create a new document.",
                    ),
                ),
                (
                    "description",
                    text("Short summary of what this specification document covers."),
                ),
            ],
        ),
        Tool::DeleteSpecDoc => object(
            &[(
                "doc",
                id(SpecDocId::PREFIX, "The specification document to delete."),
            )],
            &[],
        ),
        Tool::UpsertSpec => object(
            &[
                (
                    "doc",
                    id(
                        SpecDocId::PREFIX,
                        "The specification document this specification belongs to.",
                    ),
                ),
                ("title", text("Short title of the specification.")),
                ("body", text("Full requirement or design details.")),
                (
                    "category",
                    text("Free-form tier-1 category within the document."),
                ),
                (
                    "status",
                    one_of_values(
                        [SpecStatus::Draft, SpecStatus::Approved],
                        "Whether this specification is a draft or approved.",
                    ),
                ),
            ],
            &[
                (
                    "id",
                    id(
                        SpecId::PREFIX,
                        "Existing specification id to update. Leave out to create a new one.",
                    ),
                ),
                ("code", text("Optional short code such as REQ-1 or AUTH-2.")),
                (
                    "subcategory",
                    text("Optional free-form tier-2 subcategory within `category`."),
                ),
                (
                    "order",
                    count("Optional explicit sort order within the document."),
                ),
            ],
        ),
        Tool::DeleteSpec => object(
            &[("spec", id(SpecId::PREFIX, "The specification to delete."))],
            &[],
        ),
        Tool::ReorderSpecs => object(
            &[
                (
                    "doc",
                    id(SpecDocId::PREFIX, "The specification document to reorder."),
                ),
                (
                    "order",
                    array(
                        id(SpecId::PREFIX, "Specification id in the desired order."),
                        "Ordered list of specification ids belonging to `doc`.",
                    ),
                ),
            ],
            &[],
        ),
        Tool::ListCodebases => object(&[], &[]),
        Tool::AddCodebase => object(
            &[
                (
                    "name",
                    text("Short name for the codebase, such as backend or web."),
                ),
                ("path", text("Local filesystem path to the git repository.")),
            ],
            &[
                (
                    "default_branch",
                    text("Default branch name (defaults to main)."),
                ),
                (
                    "repository",
                    text("Optional hosted repository slug such as owner/repo."),
                ),
            ],
        ),
        Tool::ListEnvironments | Tool::Environments => object(&[], &[]),
        Tool::EnvHttp => object(
            &[
                (
                    "environment",
                    json!({"type":"string","description":"Environment id from environments"}),
                ),
                (
                    "method",
                    json!({"enum":["GET","HEAD","POST","PUT","PATCH","DELETE"]}),
                ),
                (
                    "path",
                    json!({"type":"string","description":"Path under the capability base URL"}),
                ),
            ],
            &[
                (
                    "query",
                    json!({"type":"object","additionalProperties":{"type":"string"}}),
                ),
                (
                    "headers",
                    json!({"type":"object","additionalProperties":{"type":"string"}}),
                ),
                ("body", json!({"description":"JSON request body"})),
                (
                    "operation_id",
                    json!({"type":"string","description":"Stable operation id for duplicate requests"}),
                ),
            ],
        ),
        Tool::UpsertEnvironment => object(
            &[
                (
                    "name",
                    text("Human name for the environment, such as local or production."),
                ),
                ("kind", environment_kind()),
                (
                    "purpose",
                    one_of_values(
                        [
                            EnvironmentPurpose::Compute,
                            EnvironmentPurpose::Preview,
                            EnvironmentPurpose::Development,
                            EnvironmentPurpose::Staging,
                            EnvironmentPurpose::Production,
                        ],
                        "Role this environment serves.",
                    ),
                ),
                ("status", environment_status()),
            ],
            &[
                (
                    "id",
                    id(
                        EnvironmentId::PREFIX,
                        "Existing environment id to update. Leave out to create a new one.",
                    ),
                ),
                ("url", text("Optional preview or deployment URL.")),
            ],
        ),
        Tool::AddEvidence => object(
            &[
                (
                    "task",
                    id(TaskId::PREFIX, "The task this evidence belongs to."),
                ),
                ("kind", evidence_kind()),
                (
                    "summary",
                    text("Short description of what this evidence shows."),
                ),
            ],
            &[
                (
                    "captured_on",
                    id(
                        EnvironmentId::PREFIX,
                        "Environment where this evidence was captured. Defaults to local.",
                    ),
                ),
                (
                    "file",
                    id(
                        FileId::PREFIX,
                        "Optional stored project file associated with this evidence.",
                    ),
                ),
            ],
        ),
        Tool::ClassifyBatch => object(
            &[
                (
                    "question",
                    text("The classification question applied independently to each item."),
                ),
                (
                    "options",
                    json!({
                        "type": "array",
                        "minItems": 2,
                        "maxItems": 32,
                        "description": "Between 2 and 32 labelled choices.",
                        "items": object(
                            &[
                                ("name", text("Short option identifier returned as the pick.")),
                                ("description", text("Clear criteria for choosing this option.")),
                            ],
                            &[],
                        ),
                    }),
                ),
                (
                    "items",
                    json!({
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 64,
                        "description": "Between 1 and 64 text items to classify in parallel.",
                        "items": text("One item to classify."),
                    }),
                ),
            ],
            &[],
        ),
    }
}

fn environment_kind() -> Value {
    one_of(
        vec![
            variant(
                "local",
                object(
                    &[],
                    &[
                        (
                            "machine",
                            id(MachineId::PREFIX, "Optional local machine id."),
                        ),
                        ("workdir", text("Optional working directory path.")),
                    ],
                ),
            ),
            variant(
                "homebox",
                object(
                    &[
                        ("instance", text("Homebox instance base URL.")),
                        ("project_id", text("Homebox project id.")),
                        ("project_name", text("Homebox project name.")),
                        (
                            "environment",
                            text("Homebox environment name such as dev, staging, or production."),
                        ),
                    ],
                    &[],
                ),
            ),
        ],
        "Whether the environment is local or hosted through Homebox.",
    )
}

fn environment_status() -> Value {
    one_of(
        vec![
            unit("active", "Environment is active and ready."),
            unit("deploying", "Environment is currently deploying."),
            unit("stopped", "Environment is stopped."),
            variant(
                "failed",
                object(&[("reason", text("Why the environment failed."))], &[]),
            ),
        ],
        "Operational status of the environment.",
    )
}

fn evidence_kind() -> Value {
    one_of(
        vec![
            variant(
                "browser_recording",
                object(
                    &[
                        ("of", text("URL or page that was recorded.")),
                        (
                            "steps",
                            array(
                                evidence_step(),
                                "Interaction steps recorded in the browser.",
                            ),
                        ),
                    ],
                    &[],
                ),
            ),
            variant(
                "screenshot",
                object(&[("of", text("URL or page shown in the screenshot."))], &[]),
            ),
            variant(
                "command_log",
                object(
                    &[("command", text("Command that was executed."))],
                    &[(
                        "exit_code",
                        json!({
                            "type": "integer",
                            "description": "Optional process exit code.",
                        }),
                    )],
                ),
            ),
            variant(
                "metric",
                object(
                    &[
                        ("name", text("Metric name, such as p99_ms or throughput.")),
                        ("value", text("Measured value as text.")),
                    ],
                    &[("unit", text("Optional unit, such as ms, req/s, or %."))],
                ),
            ),
            variant(
                "artifact",
                object(
                    &[(
                        "media_type",
                        text("MIME media type of the attached artifact."),
                    )],
                    &[],
                ),
            ),
        ],
        "Kind of evidence being attached to the task.",
    )
}

fn evidence_target() -> Value {
    one_of(
        vec![
            variant(
                "url",
                text(
                    "The `address` `start_process` returned for your server, or a page under \
                     it, such as http://127.0.0.1:40123/.",
                ),
            ),
            variant(
                "page",
                text("A file in your working directory, such as index.html."),
            ),
        ],
        "Where the recording starts.",
    )
}

fn evidence_step() -> Value {
    one_of(
        vec![
            variant(
                "click",
                text("Click the first element this CSS selector finds."),
            ),
            variant(
                "type",
                object(
                    &[
                        ("into", text("The CSS selector of the field to type into.")),
                        ("text", text("What to type, at most 200 characters.")),
                    ],
                    &[],
                ),
            ),
            variant(
                "press",
                text("A key to press on what has focus, such as Enter or Tab."),
            ),
            variant(
                "wait",
                json!({
                    "type": "integer",
                    "minimum": 0,
                    "maximum": x100_core::evidence::MAX_WAIT_MS,
                    "description": "Milliseconds to pause.",
                }),
            ),
            variant(
                "visit",
                text("A path of the same address to open, starting with /, such as / to reload."),
            ),
        ],
        "One step.",
    )
}

fn environment() -> Value {
    text("The Homebox environment, such as production or dev. Leave it out for the linked one.")
}

/// An object with `required` fields and `optional` ones, which may also be null, and no others.
fn object(required: &[(&str, Value)], optional: &[(&str, Value)]) -> Value {
    let mut properties = Map::new();
    for (name, schema) in required {
        properties.insert((*name).into(), schema.clone());
    }
    for (name, schema) in optional {
        properties.insert((*name).into(), nullable(schema.clone()));
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        "additionalProperties": false,
    })
}

fn nullable(schema: Value) -> Value {
    let description = schema.get("description").cloned();
    let mut out = json!({ "anyOf": [schema, { "type": "null" }] });
    if let Some(d) = description {
        out["description"] = d;
    }
    out
}

/// An enum's variant by its serde name, holding `inner`: `{"<name>": inner}`.
fn variant(name: &str, inner: Value) -> Value {
    json!({
        "type": "object",
        "properties": { name: inner },
        "required": [name],
        "additionalProperties": false,
    })
}

/// A variant with no data, which serde writes as its bare name.
fn unit(name: &str, description: &str) -> Value {
    json!({ "const": name, "description": description })
}

fn one_of(options: Vec<Value>, description: &str) -> Value {
    json!({ "oneOf": options, "description": description })
}

/// One of these values, each written as serde writes it.
fn one_of_values<T: Serialize, const N: usize>(values: [T; N], description: &str) -> Value {
    let values: Vec<Value> = values
        .iter()
        .map(|v| serde_json::to_value(v).expect("a unit variant serialises"))
        .collect();
    json!({ "type": "string", "enum": values, "description": description })
}

/// The states a task can be in, as `search_tasks` names them.
fn task_status() -> Value {
    let values: Vec<Value> = task_search::ALL.iter().map(|s| json!(s.name())).collect();
    json!({ "type": "string", "enum": values })
}

fn text(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

/// A task's size: a whole number from 1 to 5, with the scale as the one place in core words it.
fn size() -> Value {
    json!({
        "type": "integer",
        "minimum": x100_core::size::SIZE_MIN,
        "maximum": x100_core::size::SIZE_MAX,
        "description": x100_core::size::guidance(),
    })
}

fn count(description: &str) -> Value {
    json!({ "type": "integer", "minimum": 0, "description": description })
}

fn array(items: Value, description: &str) -> Value {
    json!({ "type": "array", "items": items, "description": description })
}

/// An id as it is written: its kind's prefix, an underscore and a ULID. No example id is given, so
/// a model has none to copy in place of a real one.
fn id(prefix: &str, description: &str) -> Value {
    json!({
        "type": "string",
        "pattern": format!("^{prefix}_[0-9A-HJKMNP-TV-Z]{{26}}$"),
        "description": format!(
            "{description} An id you were given, `{prefix}_` and 26 letters and digits; never \
             make one up."
        ),
    })
}

fn files() -> Value {
    array(
        id(FileId::PREFIX, "A file of the project's."),
        "Files to attach, by id; often none.",
    )
}

fn timestamp(description: &str) -> Value {
    count(&format!("{description} Milliseconds since the Unix epoch."))
}

fn money(description: &str) -> Value {
    count(&format!(
        "{description} In millionths of a US dollar: 1000000 is one dollar."
    ))
}

fn percent(description: &str) -> Value {
    json!({ "type": "integer", "minimum": 0, "maximum": 100, "description": description })
}

fn effort(description: &str) -> Value {
    one_of_values(Effort::ALL, description)
}

fn effort_range(description: &str) -> Value {
    let mut s = object(
        &[
            ("min", effort("The lowest.")),
            ("max", effort("The highest, not below the lowest.")),
        ],
        &[],
    );
    s["description"] = json!(description);
    s
}

fn progress() -> Value {
    let mut s = object(
        &[(
            "note",
            text("Where the task stands: what is done, what is next, what was decided."),
        )],
        &[(
            "done",
            percent("How much of the task is done, as a percentage from 0 to 100, if you can say."),
        )],
    );
    s["description"] = json!("Your progress note on the task.");
    s
}

fn recipient() -> Value {
    one_of(
        vec![
            unit("builder", "The builder, reachable by the project lead."),
            variant(
                "agent",
                id(AgentId::PREFIX, "Your manager or an agent below you."),
            ),
        ],
        "Who receives the message.",
    )
}

fn observed() -> Value {
    one_of(
        vec![
            variant(
                "task",
                id(
                    TaskId::PREFIX,
                    "A task you delegated, or one under a task you delegated or hold.",
                ),
            ),
            variant(
                "message",
                id(MessageId::PREFIX, "A message you sent or received."),
            ),
            variant("job", id(JobId::PREFIX, "A job you scheduled.")),
        ],
        "Optional. Something to report the state of now, so you learn at once that it has \
         happened. Reading it changes nothing and gives you nothing more than you may see.",
    )
}

fn delegatee() -> Value {
    one_of(
        vec![
            variant(
                "child",
                id(
                    AgentId::PREFIX,
                    "An existing agent under you. Prefer reusing an existing worker for \
                     continuity across turns, follow-ups, and fixes.",
                ),
            ),
            variant(
                "new_worker",
                object(
                    &[
                        (
                            "role",
                            text(
                                "The new worker's role. Prefer durable general-purpose roles \
                                 (such as Backend worker, Frontend worker, Evaluator) over \
                                 one-off task names unless a true specialist is needed.",
                            ),
                        ),
                        ("charter", text("What it is for and how it works.")),
                    ],
                    &[
                        (
                            "effort",
                            effort_range(
                                "Leave it out: a new worker has your range, and the project lead changes it with `set_effort`.",
                            ),
                        ),
                        (
                            "manager",
                            json!({
                                "type": "boolean",
                                "description": "Set true if this new worker should be a manager \
                                                (able to create workers, raise tasks, delegate, \
                                                and review reports). Defaults to false.",
                            }),
                        ),
                        (
                            "max_concurrency",
                            json!({
                                "type": "integer",
                                "minimum": 1,
                                "description": "Maximum number of concurrent tasks this worker \
                                                may run in parallel. Defaults to 1.",
                            }),
                        ),
                    ],
                ),
            ),
        ],
        "Who takes the task: prefer an existing `child` worker for continuity, or start a \
         `new_worker` for a new enduring role, parallel work, or a specialist.",
    )
}

fn delegated() -> Value {
    one_of(
        vec![
            variant(
                "new",
                object(
                    &[
                        ("title", text("A short title.")),
                        ("ask", text("What the task asks for, in full.")),
                        ("attachments", files()),
                    ],
                    &[
                        (
                            "parent",
                            id(
                                TaskId::PREFIX,
                                "The task it is part of: one you hold, or a planned one under it. \
                                 Leave it out when you hold one task, which it then goes under.",
                            ),
                        ),
                        (
                            "spec_links",
                            spec_links(
                                "Specific spec sections or line items this delegated task serves, \
                                 across BRD, PRD and ADD.",
                            ),
                        ),
                        (
                            "spec_ids",
                            array(
                                text(
                                    "A first-class specification this task serves, by its id (`spc_...`) or its code (such as `PRD-105`).",
                                ),
                                "First-class specification ids this task serves.",
                            ),
                        ),
                        (
                            "codebases",
                            array(
                                id(CodebaseId::PREFIX, "A codebase this task touches."),
                                "Codebases this task touches. Leave empty for the primary codebase.",
                            ),
                        ),
                    ],
                ),
            ),
            variant(
                "raised",
                id(TaskId::PREFIX, "A task raised earlier that nobody holds."),
            ),
            variant(
                "held",
                id(
                    TaskId::PREFIX,
                    "A task you hold with no tasks under it, handed on whole to one of your own \
                     agents instead of opening a task under it for them.",
                ),
            ),
        ],
        "The task: a new one, one raised earlier, or one you hold and hand on.",
    )
}

fn spec_part() -> Value {
    let mut part = object(
        &[(
            "spec",
            one_of_values([SpecKind::Brd, SpecKind::Prd, SpecKind::Add], "Which spec."),
        )],
        &[
            (
                "section",
                text(
                    "A heading of that spec, as it is written there. Leave it out if linking by \
                     a unique `item` code or text, or for a spec with no headings.",
                ),
            ),
            (
                "item",
                text(
                    "A specific bullet or numbered line item in that spec (by its requirement \
                     code such as BRD-1 or by its text). Leave it out only to link to a whole \
                     section.",
                ),
            ),
        ],
    );
    part["description"] = json!(
        "A section or specific line item of a spec this task serves. The project lead's work at the top \
         of the tree links to at least one, and any subtask may link to specific line items too."
    );
    part
}

fn spec_links(description: &str) -> Value {
    array(spec_part(), description)
}

fn verdict() -> Value {
    one_of(
        vec![
            unit("accept", "Accept the report and merge the work."),
            variant(
                "send_back",
                object(
                    &[("note", text("What is missing or wrong."))],
                    &[("effort", effort("Set only to ask for more effort."))],
                ),
            ),
            variant(
                "discard",
                object(
                    &[(
                        "reason",
                        text("Why this task is closed without merging its branch."),
                    )],
                    &[],
                ),
            ),
        ],
        "Accept, send back, or discard without merging.",
    )
}

fn agent_outcome() -> Value {
    one_of(
        vec![
            unit("completed", "The task is done."),
            variant(
                "failed",
                object(&[("reason", text("Why it could not be done."))], &[]),
            ),
        ],
        "How the task ended.",
    )
}

fn schedule() -> Value {
    one_of(
        vec![
            variant("once", object(&[("at", timestamp("When it fires."))], &[])),
            variant(
                "every",
                object(
                    &[
                        ("first", timestamp("When it first fires.")),
                        ("every", interval()),
                    ],
                    &[],
                ),
            ),
        ],
        "When the job fires.",
    )
}

/// A [`std::time::Duration`] as serde writes it.
fn interval() -> Value {
    let mut s = object(
        &[
            ("secs", count("Whole seconds.")),
            (
                "nanos",
                count("And nanoseconds, below a second; usually 0."),
            ),
        ],
        &[],
    );
    s["description"] = json!("The time between firings.");
    s
}

fn job_request() -> Value {
    one_of(
        vec![
            variant(
                "wake",
                object(
                    &[
                        ("agent", id(AgentId::PREFIX, "You or one of your agents.")),
                        ("note", text("What the agent is woken with.")),
                    ],
                    &[],
                ),
            ),
            variant(
                "delegate",
                object(
                    &[
                        ("to", id(AgentId::PREFIX, "One of your agents.")),
                        ("title", text("The task's title.")),
                        ("ask", text("What the task asks for.")),
                        ("effort", effort("The effort it needs.")),
                    ],
                    &[],
                ),
            ),
        ],
        "What the job does when it fires.",
    )
}

/// One entry of a task's list of models.
fn model_choice() -> Value {
    object(
        &[
            (
                "model",
                text("An allowed model's name, from ALLOWED HARNESSES & MODELS."),
            ),
            (
                "effort",
                effort("The effort to run it at, one the model offers."),
            ),
        ],
        &[(
            "harness",
            id(
                HarnessId::PREFIX,
                "The harness, the account, to run it on, from ALLOWED HARNESSES & MODELS. Leave \
                 it out for any allowed harness that offers the model.",
            ),
        )],
    )
}

fn lead_spec() -> Value {
    object(
        &[
            ("role", text("The lead's role, such as Tech.")),
            ("charter", text("What the lead is for and how it works.")),
            ("effort", effort_range("The range its drivers may run at.")),
            ("budget", money("Its budget.")),
        ],
        &[],
    )
}

fn skill_ref() -> Value {
    object(
        &[
            (
                "scope",
                one_of(
                    vec![
                        unit("shared", "Shared in the project."),
                        variant("agent", id(AgentId::PREFIX, "The agent whose own it is.")),
                    ],
                    "Whose skill it is.",
                ),
            ),
            ("name", text("The skill's name.")),
        ],
        &[],
    )
}

/// One requirement of a report's coverage.
fn covered() -> Value {
    object(
        &[
            (
                "requirement",
                text("The requirement in a sentence: an item of the ask, or the spec item's text."),
            ),
            (
                "met",
                json!({ "type": "boolean", "description": "Whether the work meets it." }),
            ),
            (
                "how",
                text(
                    "How you checked it, with which inputs, the hard ones the ask names among them.",
                ),
            ),
        ],
        &[
            (
                "spec",
                text(
                    "The spec item it is, as the task names it (such as PRD-3, or \
                     PRD: Export > Tables), or its `spc_` id. Every one the task links must be \
                     given.",
                ),
            ),
            (
                "evidence",
                array(
                    id("evi", "Evidence that shows it."),
                    "Evidence items from `add_evidence` or `record_evidence`.",
                ),
            ),
            (
                "ran",
                object(
                    &[
                        ("command", text("The command you ran.")),
                        ("result", text("What it gave, in short.")),
                    ],
                    &[],
                ),
            ),
        ],
    )
}

fn evidence_draft() -> Value {
    object(
        &[
            ("kind", evidence_kind()),
            (
                "summary",
                text("Short description of what this evidence shows."),
            ),
        ],
        &[
            (
                "captured_on",
                id(
                    EnvironmentId::PREFIX,
                    "Environment where this evidence was captured. Defaults to local.",
                ),
            ),
            (
                "file",
                id(
                    FileId::PREFIX,
                    "Optional stored project file associated with this evidence.",
                ),
            ),
        ],
    )
}

mod proposal;

#[cfg(test)]
mod tests;
