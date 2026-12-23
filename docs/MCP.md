# The builder's MCP server

`x100-mcp` lets an outside agent, such as Claude Code, be a project's builder. Over MCP it does what the builder
does in the app or the terminal interface: it imports a folder as a project, talks to the project lead, reads the specs,
the tasks and their evidence, and settles what waits for the builder. The app shows the same project live
meanwhile, since both are clients of one daemon.

The design is in `docs/ARCHITECTURE.md`, [The builder's MCP server](ARCHITECTURE.md#the-builders-mcp-server).

## Register it with Claude Code

Build it, then add it as a stdio server named `x100`:

```sh
cargo build --release -p x100-mcp -p x100d
claude mcp add x100 -- /home/you/code/x100/target/release/x100-mcp
```

Claude Code then lists its tools as `mcp__x100__<tool>`, for example `mcp__x100__send`. The server finds the
daemon as the app and `x100` do: at the default socket, starting the `x100d` beside it if nothing answers. Give
`--socket PATH` for another daemon, `--daemon PATH` to start one there, and `--connect-timeout SECS` to wait
longer for it. The server answers its client at once and reaches the daemon on the first call.

## The loop

1. `new_project` with `kind=local` and `path` opens an existing folder, named by `name` if given, else from the folder's metadata (see `projects.create`), and with `message` sends the first message. Change
   what matters first with `settings` and `change_setting`.
2. `send` talks to the project lead. A message answers the project lead's oldest open question unless `in_reply_to` names
   another or `new_thread` is set, as the app and the terminal do (**proposed (project lead, 2026-11-28)**).
3. `wait` returns when something new happens: any event, a chat line that is not yours (`until=chat`),
   something new waiting for you (`until=inbox`), or the team going idle (`until=idle`). It reports the new chat
   and log lines and what waits, and ends with the `after=` to pass next time.
4. `inbox` lists what waits for you across projects, and each item names the tool that settles it: `send` for a
   question, `decide` for a held action, `merge_diff` and `review_merge` for a merge, `resume` and
   `start_again` for paused or stopped work.
5. `chat`, `thread`, `specs`, `tasks`, `task`, `files`, `read_file`, `team`, `skills`, `read_skill`, `write_skill` and `log`
   read and manage the project. `post` writes on a task, a file, a line of a merge, or the lead chat.

Ids carry their kind: `prj_` project, `msg_` message, `tsk_` task (or its number, `T-004`), `agt_` agent,
`act_` held action, `cmt_` comment, `fil_` file, `evi_` evidence.
A tool that takes `project` may leave it out when there is only one project, or name the project.

No tool answers from what the server held before it lost the daemon. While the connection is down, or the
daemon now runs another build, every call is refused with what is wrong and how to recover: a daemon that
stopped is started again (`x100d`), and a daemon of another build means restarting the MCP server so it is the
daemon's build. A call the connection went down under says so too, with what it had answered or how it failed. Once a daemon of
the server's own build answers again, the calls answer from it.

## Tools

| Tool | What it does |
|---|---|
| `projects` | Lists every project with its folder, agents, state and how much waits. |
| `new_project` | Immediately creates a ready project. Use `kind=new` with `name`, `kind=local` with an absolute `path`, or `kind=repository` with `provider`, `owner` and `repo`. A local folder takes an optional `name`; without it the name is inferred in the daemon: the Cargo package or workspace package name, then `package.json`'s name, then `pyproject.toml`'s project or Poetry name, then the first heading of `README.md`, then the folder name. An optional `message` starts the project lead. |
| `delete_project` | Deletes a project and x100's data for it. Remote cleanup is off unless asked for. |
| `settings` | Reads a project's settings, each setting with the change that sets it, the chat pick the project lead runs on, and the harness accounts with their models. |
| `change_setting` | Changes one setting, in the protocol's `SettingChange` form. The delegation bounds are `{"max_delegation_depth": 4}`, how far below the project lead a delegated run may be, and `{"max_open_children": 32}`, how many delegated runs one run may have open at once; each is 1 or more, and only the builder changes them. `{"agents_review": "finished_work"}` lets tasks land once the check passes and reviews the finished work once; `"every_part"`, the default, reviews each task before it lands. `{"code_mode": true}` turns Claude Code's experimental Code Mode on for Claude terminal connections started afterwards (off by default). `{"pipeline": [{"name": "ship", "command": "make ship", "environment": "staging", "needs_yes": true}]}` sets the release stages in order, after the after-merge command; an empty list clears them. Stages are kept and shown, and none runs yet. |
| `environments` | Lists project environments, HTTP policies and vault references. |
| `set_environment_http`, `remove_environment_http` | Configure or remove a capability on an existing environment. |
| `reconcile_environment_http` | Record that the builder checked the upstream outcome of an unknown write. |
| `daemon_settings` | Reads the daemon's own settings, which hold for every project: each with its value, whether it is the default and what the default is, what it does, and the `change_daemon_setting` call that changes it, in the words of the app's and the terminal's daemon page. Also the decision models connected and whether each is on, with no credential. |
| `change_daemon_setting` | Changes one daemon setting by `name`, with `value` as it would be typed (`70`, `4`, `10m`, `50G`, an absolute path, `on`/`off`) or `reset: true` for its default, and answers with its new line. What the daemon refuses comes back in its words. `name=decision_model value="gemini off"` turns a connected decision model on or off. A switch that asks first, today `run_without_sandbox`, is never turned on by one call: see below. |
| `release_window` | Ends a usage window's hold that x100 set wrongly, on a login (`login`, its directory) or a key's harness (`harness`), by the window's name (`window`), and says what the window held and the words it was held on. The window reads as unknown until its harness next reports it. A window that holds no work back is refused. The daemon's `harnesses.release_window`, which no agent can reach. |
| `send` | Sends a message to the project lead, with attachments. A `model`, an `effort` or both set the project's chat pick, which the project lead runs on until it is picked again; `model: "auto"` sets it back to Auto, and neither leaves it as it is. `fix_subagents: true` runs every lead and worker on the picked model too, each at its own effort, overriding a task's list of models; `false` lets the router choose theirs again. It needs a model, given now or picked before; left out, it stays as it is, and alone it changes only that. `settings` shows the pick. |
| `chat` | Reads the chat after a point, with open questions marked, and the project lead's state. |
| `thread` | Search run, project lead and task threads (`thread_kind: run|lead|task`), or read a bounded page by `thread`, `run` (`RunId`), or a returned `around` reference, with `byte_budget` (default 32768, maximum 262144) and a `continuation` cursor. Task reads include authorized `BoundRun` links. Before starting or resuming work, use `query` with `task_state=done` and `landed=true` to find earlier landed work. Use `kind=subagent` to list recent children (including unattributed children marked `Partial::Unattributed`) and pass the returned child thread to read it. Other block kinds are message, thinking and tool. Agents use the scope of their authenticated run: a run reads its immediate `parent_run` but not its grandparent, and a `Review` run and the runs under it never read the author's runs, rows or FTS snippets. The builder uses `threads.search`. |
| `specs` | Lists the Markdown files under the project's spec folder at main's head, each heading with its `path#anchor` link and the tasks that link it, and the links main no longer has; with `path`, returns that file's text and the commit it was read at. Read only: specs are files in the repository and change through the project lead's work like any file. Refused while the project's `specs` setting is off. The daemon's `specs.list` and `specs.read`. |
| `post` | Posts on a task (`tsk_...` or `T-NNN`), a file (`fil_...`), or the project lead chat (`lead`). Changes no state. With `file` and `line` on a task under review, anchors the post to a line of the merge diff. `attachments` go with `lead` only. |
| `tasks` | Reads the task tree as the Tasks tab shows it. With any of `query` (words in the number, id, title, description, comments or spec links), `status`, `assignee`, `parent`, `under` (any task above), `spec`, `priority`, `size`, `level`, `opened_after`, `opened_before` or `limit`, lists the matching tasks in opening order with their roadmap numbers instead, across every state. The filter is the Tasks tab's and the agents' `task { search }`'s, read by the same matcher in `x100_core::task_search`; a field that takes a list also takes one value alone. |
| `tasks_over_time` | How many tasks stood in each status at the end of each bucket over `24h`, `7d`, `30d` or `all`, oldest first: the Tasks tab's chart, from the daemon's `tasks.series`. `bucket_minutes` sets the bucket; left out, it follows the range. |
| `task` | Reads a task by its id or number (`T-004`): assignee, status (Open, Pending, In progress, In review with its review state, Done, Cancelled), progress, thread, evidence and merge, and the latest report's merge request (branch, reported commit, files and lines) and coverage, the requirements not met first, as its reviewer reads them. The agents' `task { read }` reads the same record. It ends with the threads that acted for the task, each with the key `thread` reads. |
| `review_report` | Approves or cancels a report that waits on the builder's review: the project lead's report on the builder's own task, which stays In review when it reports the work failed, or a report whose Review run said it cannot see the work. `approve` lands what the task holds and it is Done; `cancel` closes it Cancelled with a `reason`. The daemon's `tasks.review`. |
| `look_again` | Answers a Review run that said it cannot see the work it reviews, once the builder fixed what it could not see: the same Review run gets a new input with the builder's `note` and goes on to its verdict. `inbox` lists such a run. The daemon's `tasks.look_again`. |
| `set_task_size` | Sets or changes a task's size, 1 to 5, with the reason its timeline shows. `tasks` and `task` show the size next to the priority. |
| `task_throughput` | Reads the project's tasks over time, the daemon's `tasks.throughput`, as a table: for each UTC `day` (the default) or `hour`, opened, done (once, at a task's first merge), cancelled, reflections closed (never in done) and open at the end, with totals. `from` and `to` take `2026-12-01` or `2026-12-01T13:00`, and `to` covers the day or hour it names; left out, the range is the project's whole life. It takes the `tasks` tool's filters (`query`, `status`, `assignee`, `parent`, `under`, `spec`, `priority`, `size`, `level`), read at each bucket's end as the Tasks view's chart reads them. `x100 tasks throughput` gives the same numbers. |
| `merge_diff` | Reads a page of a task's merge with the comments on its lines. |
| `review_merge` | Approves a merge, sends it back with a note, or runs its check again. |
| `files` | Lists the project's files and evidence. |
| `read_file` | Returns a text file inline, and saves a binary one on this machine and gives its path. |
| `inbox` | Lists what waits for the builder across projects: every question of the project lead's not yet answered, one line each, with the `in_reply_to` that answers it, what else waits in each project's dock, and the open cards of each project's chat, read with `needs.open` from the lead thread the cards are stored in. The same items `x100 waiting` lists and the sidebar counts. A settled card is not listed. |
| `decide` | Approves or denies a held action. |
| `team` | Reads the team tree with each agent's state, task and connection, and what its builds take on the disk once measured (`builds 12.3 GB`, and past the daemon's `build_output_cap`, `over the 30.0 GB cap`). |
| `usage` | The project's tokens: input (uncached, read from cache, written to cache), output and each agent's total; with `agent` (id or name), that agent's. With `by_tool` set it adds where the input goes by tool, from the daemon's `usage.tools`: for each tool and each shell program (the command's real program, and how many calls were piped through `head` or `tail`) the calls, the tokens their results returned, the tokens later requests carried them for (a result is read again by every later request of its conversation until it is compacted) and that as a share of the input, then the twenty calls carried most, each with its thread and position. Sizes are estimates, about four characters a token. |
| `skills` | Lists skills in the machine-wide library and, when `project` is given, that project's overrides, showing each skill's origin, revision, shadowing and read-only assets path. |
| `read_skill` | Reads one skill's full markdown and metadata (origin, revision, whether it shadows or is shadowed, and assets path) from the library or a project override. |
| `write_skill` | Writes a skill to the machine-wide library (`scope=library`) or a project override (`scope=project`, requiring `project`), enforcing `base_revision` to prevent overwriting concurrent edits. |
| `log` | Reads the Log after a point, or its latest lines. |
| `pause`, `resume` | Pauses or resumes a project. The tools wait until the local view has caught up to the recorded change before returning. |
| `stop`, `start_again` | Stops a task or an agent, or starts stopped work again. |
| `wait` | Waits until something new happens, up to a timeout, and reports what changed. |

### Environment HTTP for agents

The agent's `environments` tool returns the available HTTP capabilities for its active task without
credential names or references. `env_http` takes `environment`, `method` and `path` plus optional
`query` and `headers` string maps, a JSON `body` and an `operation_id`. Paths start with a slash
and are relative to the configured base path. The daemon accepts GET, HEAD, POST, PUT, PATCH and
DELETE when enabled. GET and POST are the default. A held reply gives the action id as the operation
id. Approval sends the request held in memory once. Repeat the call with its id to retrieve the
recorded status or output. To deduplicate a request whose first reply may be lost, supply a fresh
`act_` ULID in the initial call.

The builder's `set_environment_http` takes a capability object. `credential` is a vault reference
scoped to the project and authority, including any non-default port. `auth_header_template` is an
object with `name` and `template`, such as `{"name":"authorization","template":"Bearer {credential}"}`.
`allowed_paths` and exact `read_endpoints` apply to the effective path including the base path.
`allowed_addresses` is a list of explicitly granted IPs. Production requires HTTPS and defaults to
disclosing no body fields. The builder can approve named scalar JSON fields and response headers.
The builder's held action shows the effective request with sensitive values masked. The agent's
log and task evidence follow the production disclosure policy.

### A switch that asks first

`change_daemon_setting` turns on a setting the app asks about before it turns it on (`Field::ask_before_on` in
`x100_client::daemon_settings`, today running connections without a sandbox) only in a second call. The first call is
refused, changes nothing, and says the app's question and a code made at random then. A later call that gives the
same name and value with `confirm` set to that code turns it on. The code is for that setting and value only,
works once, lasts five minutes and lives in the server's memory, so no single call can turn the switch on however
it is written. Turning such a switch off needs no code. Every change, either way, is recorded in the daemon's log
as the builder's, as one from the app is: the two cannot be told apart there.

## What it leaves to the app

- Credentials, harness sign-in and API keys, integrations, and connecting or removing a decision model, which
  takes its key. No builder MCP tool takes or shows a credential value.
- Methods the daemon has that no tool wraps yet: renaming and archiving a project, a lead's
  budget, an agent's effort range and looks, reverting a team change, reflecting
  now, previews and deploys, taking back a path, and cancelling a job.

The Log defaults to compact successful outcomes. `housekeeping=true` adds warm-period jobs,
checkpoints, context reports, turn charges and branch refreshes; `raw=true` returns every event.
Each compact row's `#sequence` is its stable reference. A later page may return that reference
again with an increased cumulative count. Replace the earlier row. The `Next: log after=N`
cursor always names the last raw event examined, even when the compact result is empty.
Pages reconstruct the projection through that cursor, so reconnecting does not reset a count.

`wait` returns new chat and new project inbox items since `after`, and one line counting changed
Log outcomes. Set `raw=true` to include raw log rows. Its `until` conditions keep their existing
meaning, including status-only chat observations. The normal `inbox` tool still lists all open items.

Routine `wait` calls with no `after`, or with the current cursor, reuse the invocation snapshot
and read only the new raw range, in batches of at most 500 events. An older explicit cursor reads
the prefix through that cursor once, then the new range through the returned sequence, and folds
the prefix to distinguish old inbox items from new ones. Compact `log` examines at most 500 new
events per page and reconstructs the prefix through the page's last raw event. This costs a prefix
read per compact page. Audit currently uses the same prefix validation. An ahead-of-log cursor,
a missing prefix or a sequence gap is an error, never a successful partial projection.

Decision cards carry their header, question and numbered options in `inbox`. Answer with
`send {in_reply_to: "msg_…", choice: 1}` or `send {in_reply_to: "msg_…", message: "Another answer"}`.
Choices start at one. Send one of `choice` and `message`; a choice records its option label and a typed
card answer records `free-form: <text>`. With no explicit reply, the oldest open card is answered.
A question takes one answer: `send` to one already answered fails before any file is uploaded. `send` reads every
file in `attach` before it uploads the first. When the daemon refuses the message, `send` says "Not sent" and
removes the files it had uploaded for it, never one that something else names. When the connection goes down
before the daemon answers, the message may have been sent: `send` says so, keeps the files and gives their ids.
Read `chat` before sending it again.

### Direct task edits

Use `create_task` with a title, or pass an `items` array for a batch. Supply a client request id when the caller may retry. MCP supplies one for a one-time creation. Reuse the request id when retrying. Each successful item returns its task id, roadmap number and revision. Assign work you are doing outside x100 with `"assignee":"builder"`. The project lead can comment on that work. To clear the parent or milestone, pass null for that field. Reopening a cancelled issue makes it Open and releases its former agent assignment.

Use `update_task` with an array of field patches. Omitted fields retain their values. A caller can send `if_revision` from a read to refuse an edit when another writer has changed the task. The result at each position describes that item. A refusal leaves the other items in effect. To discard a duplicate, supply its reason and survivor task id. To complete a task assigned to you, supply a full commit SHA reachable from main.

A task's `specs` are spec headings as `path#anchor` (`specs/product.md#signup`), checked against main when they are written and refused with the nearest headings when main lacks one. A task the builder creates needs no link, at the top or below; a task the project lead raises at the top needs one while the project's `specs` setting is on. While it is off, `specs` is refused and a task's links are hidden. The project lead reads edit notices at its next turn. An agent working on an edited task receives the change in its task thread.
