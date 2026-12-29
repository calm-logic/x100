# How Claude Code, Codex and Antigravity are run

Research notes for anyone working on the harness adapters (`crates/x100-harness`): how each program is started,
what it reports, and what running it showed. The first part covers the structured interfaces M3 drives. The
second covers running each as a terminal program on a local login, which M3T drives.

## Structured interfaces (M3)

Research for M3, 2026-11-11, from the installed versions (Claude Code 2.1.322, Codex 0.167.1), their help, the
Claude Agent SDK's types (`@anthropic-ai/claude-agent-sdk` 0.3.322, `sdk.d.ts`), the schema Codex generates
(`codex app-server generate-json-schema`), and official documentation. No model was called.

Points are marked **installed** (seen in the installed version), **docs** (documentation only) or **unknown**.
M3's real runs settle the unknowns; delete each from this file once it is settled.

### Claude Code

- **Run.** `claude -p --input-format stream-json --output-format stream-json --verbose`. JSON lines on stdin
  and stdout, alive until stdin closes. This is what the Agent SDK spawns. (installed, docs)
- **Stream.** One JSON object per line with `type` and `subtype`. Text and tool calls are blocks in `assistant`
  messages. Tool results are `user` messages with `tool_result` blocks. `result` ends a turn, exactly one per
  turn, with `usage`, `total_cost_usd`, `modelUsage`, `is_error` and `terminal_reason`. `system/init` lists
  model, tools, MCP status and `capabilities`. Also `system/api_retry`, `system/compact_boundary`,
  `rate_limit_event`. The schema is the `SDKMessage` union in `sdk.d.ts`; there is no published wire spec.
- **Control.** `control_request` and `control_response` lines in both directions: `initialize`, `interrupt`,
  `get_context_usage`, `list_models`, `can_use_tool`, hook callbacks.
- **Models.** x100 sends `initialize` and reads the models from the answer (`catalog.rs` `probe_claude`). On a busy
  machine (load 48 to 71) 2.1.354 took 15 to 21 s to answer. x100 waits 8 s at its start, and asks a program that said
  nothing again in the background for up to 60 s (`x100d` `ask_the_silent_again`, 2026-12-27). Until then it offers the
  list the program gave before, or the built-in one (`claude::models`).
- **Further turns.** Write another `user` line. (docs)
- **Session resume and prompt caching (R17, installed 2.1.322).** `--resume <session-id>` resumes a saved
  conversation on disk; `--session-id <uuid>` names one at start; `--no-session-persistence` disables disk
  storage (used only for throwaway runs). `--exclude-dynamic-system-prompt-sections` moves
  per-machine sections (cwd, environment, memory paths, git status) out of the default system prompt into the
  first user message so workers share a cached prefix. `--betas <betas...>` passes Anthropic beta headers on
  API-key requests. (installed) `--resume <id>` finds the session by its id under any project folder of its
  config directory, so it resumes from another working directory: checked on 2.1.333 with a session file
  under `projects/<dir a>/`, started from `dir b` against a local capture server, whose request held the
  earlier messages (2026-12-02). An agent's connection on its next task relies on it, with the session's files
  copied into the new sandbox's config directory.
- **Cost and context.** `total_cost_usd` is a running total at list price, so a turn's cost is the difference.
  Context fill comes from `get_context_usage` or `modelUsage[model].contextWindow`.
- **Compaction.** Send `/compact` as a user message. It auto-compacts near the window, or at `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` percent of it, unless `DISABLE_AUTO_COMPACT=1`. (docs)
- **Permission hook.** `--permission-prompt-tool stdio` sends each call needing approval as a `can_use_tool`
  control request, answered allow or deny. The turn pauses while it is pending. Calls a rule already allows
  never reach it. It works under `--bare` (settled against the fake provider).
- **MCP for one run.** `--mcp-config <file-or-json> --strict-mcp-config`. Server types: stdio, http, sse, ws.
  No Unix socket. Tools appear as `mcp__x100__<tool>`.
- **Model and effort.** `--model`, `--effort low|medium|high|xhigh|max`. `CLAUDE_CODE_EFFORT_LEVEL` overrides
  the flag, so connections get a clean environment.
- **Stop.** `interrupt` ends the turn. Closing stdin ends the process. SIGTERM exits 143 and kills the process
  trees of running Bash commands. Whether stdio MCP children are always reaped is unknown, so kill the group.
- **Provider failures.** Error categories on `assistant.error` and `api_retry.error`. Provider or account:
  `authentication_failed`, `billing_error`, `rate_limit`, `overloaded`, `server_error`, `account_on_hold`.
  Run or config: `invalid_request`, `max_output_tokens`, `model_not_found`. It retries ten times itself
  (`CLAUDE_CODE_MAX_RETRIES`) before a turn fails with `terminal_reason: "api_error"`. A prompt longer than the
  model's window fails with the words "Prompt is too long" (seen on x100's App worker, 2026-11-30), which x100
  reads as `Failure::PromptTooLong` before any category.
- **Context windows (2026-11-30).** x100 offers a Claude 5 model a window of 1,000,000 tokens and a Claude 4
  or earlier model 200,000 (`claude::context_window`, for the listed models and for any `claude-` model only
  discovery names). Claude Code refused 231,000 and 249,000 tokens to `claude-sonnet-4-6` and refused
  `claude-opus-4-6` as too long, and took 361,000 to `claude-opus-5-5`.
- **Login.** `ANTHROPIC_API_KEY` (sent as `X-Api-Key`), `ANTHROPIC_AUTH_TOKEN` (Bearer),
  `CLAUDE_CODE_OAUTH_TOKEN` (a subscription token from `claude setup-token`), or the stored login. `--bare`
  reads only the API key. With a made-up value in `CLAUDE_CODE_OAUTH_TOKEN` and no stored login, 2.1.353 sends it as
  `Authorization: Bearer` to `api.anthropic.com`, asks for no other host, and on a 401 fails without trying to
  refresh (2026-12-21, against a stand-in for the API). It leaves the variable out of the environment of the commands
  it runs (2026-12-23). So a vault reference can stand there. Anthropic's terms do not let third-party products offer claude.ai login without
  approval.
- **Proxy.** Honours `HTTPS_PROXY` and takes extra authorities from `NODE_EXTRA_CA_CERTS`. `ANTHROPIC_BASE_URL`
  moves the base URL. Main host `api.anthropic.com`. `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1` cuts the
  optional hosts.
- **Isolation.** `--bare`, `--setting-sources ""`, `--strict-mcp-config`, a per-connection `CLAUDE_CONFIG_DIR`,
  `DISABLE_AUTOUPDATER=1`. The CLI updates itself often, so record the version and feature-detect from
  `system/init.capabilities`.
- **Prices per million tokens** (docs). Fable 5.2: 8 in, 40 out. Opus 5.5: 4 and 20. Sonnet 5.5: 2 and 10.
  Haiku 5.5: 0.10 and 0.50, five times that above 100K tokens of prompt. Cache writes cost 1.25 times input
  for five minutes, twice input for an hour. Build the table from `list_models` and the live pricing page.
- **Tiers** (R5, x100's own reading). Fable and Opus are the top tier, Sonnet the mid tier, Haiku below it. The
  project lead's model is chosen by tier, so the catalogue states each one's.

### Codex

- **Run.** `codex app-server --listen stdio://`. JSON-RPC 2.0 as JSON lines: `initialize`, `initialized`,
  `thread/start`, `turn/start`. Marked experimental, and used by Codex's own IDE clients. `codex exec --json`
  is one turn per process with string-only errors, so it is not the base for an adapter. (installed)
- **Stream.** `item/agentMessage/delta`; `item/started` and `item/completed` for commands, file changes and MCP
  calls; `thread/tokenUsage/updated`; `turn/completed` with a status and `codexErrorInfo`. The schema is
  generated for the exact installed version.
- **Further turns.** `turn/start` again on the thread. `turn/interrupt` cancels.
- **Session resume (R17, installed 0.167.1).** `thread/resume` (params `threadId`, `cwd`, `approvalPolicy`,
  `sandbox`, `excludeTurns: true`) resumes a stored non-ephemeral thread in a fresh app-server process without
  rewriting history. (installed)
- **Cost and context.** Tokens only, no cost, so x100 prices them. `modelContextWindow` gives the window.
- **Compaction.** `thread/compact/start`. `model_auto_compact_token_limit` sets auto-compaction; x100 leaves it at the model's default, a backstop within a turn.
- **Permission hook.** `item/commandExecution/requestApproval` and `item/fileChange/requestApproval`. With
  Codex's own sandbox off they fire only when `approvalPolicy: "untrusted"` is sent on `thread/start`; the
  config file refuses that value. A denial is `decline` and carries no reason.
- **MCP for one run.** `-c mcp_servers.x100.url=...` with `bearer_token_env_var`, or a per-connection `CODEX_HOME`.
  stdio and HTTP. No Unix socket. Tool timeout defaults to 60 seconds.
- **Model and effort.** Set on `thread/start` and `turn/start`. Efforts low to max, plus `ultra`, which starts
  sub-agents of its own and is not offered by x100. Live list from `model/list`.
- **Stop.** `turn/interrupt`, close stdin, then SIGTERM. What it leaves running is unknown, so kill the group.
- **Provider failures.** `codexErrorInfo`. Provider: `serverOverloaded`, `internalServerError`,
  `rateLimitExceeded`, `usageLimitExceeded`, `unauthorized`, `httpConnectionFailed`,
  `responseStreamDisconnected`. Run: `badRequest`, `contextWindowExceeded`, `sandboxError`, `modelNotFound`.
  `error{willRetry:true}` means it is still retrying. `contextWindowExceeded` comes with "Codex ran out of room in
  the model's context window. Start a new thread or clear earlier history before retrying." (Codex 0.171.0's
  schema and program, no live recording). x100 reads it as `Failure::PromptTooLong`.
- **Code-mode host.** Codex runs its `exec` tool, the way its models reach x100's tools, in
  `codex-code-mode-host`, found next to the `codex` program. Without it, 0.171.0 sends one `warning`
  notification at the first turn, "Code Mode is unavailable because failed to spawn code-mode host
  <path>: host executable was not found. Code mode will fail closed; enable `features.code_mode_host` and
  install `codex-code-mode-host`.", and nothing else: no tool call fails and the turn ends completed, with the
  model describing the failure in its own words. The warning's reason varies (a missing host, the feature
  off), and so does its ending: "Code mode will fail closed" leaves the model no `exec`, while "Falling back to
  direct tools" still reaches x100's tools. Any code-mode outage that fails closed, whatever its reason, fails
  the connection and blocks the harness (`Blocked::ProgramMissing`) until the builder acts, and the Log line says
  so: "Codex is blocked until you act: its code mode failed closed, so its model cannot reach x100's tools.
  Codex said: …". A fallback is passed on as a warning only. The model's words are not read. Recorded against the fake provider in
  `crates/x100-harness/fixtures/failures/` and checked by
  `x100-harness --test codex codex_without_its_code_mode_host_fails_as_a_missing_program`.
- **Login.** Cleanest for a placeholder: a custom provider in `config.toml` with `base_url` and `env_key`.
  ChatGPT login is OAuth with refresh, not a static token.
- **Proxy.** `CODEX_CA_CERTIFICATE` for the authority. It honours `HTTPS_PROXY`. With its optional features
  on it reaches for chatgpt.com and github.com; with x100's list turned off it reaches for nothing else.
- **Isolation.** A per-connection `CODEX_HOME` with a config x100 writes: `project_doc_max_bytes=0`,
  `sandbox_mode="danger-full-access"`, `approval_policy="never"`, `check_for_update_on_startup=false`, and
  `[agents] enabled=false`, without which Codex 0.171 offers the model `spawn_agent` and its other sub-agent
  tools even with the deprecated `[features] multi_agent=false`.
- **Prices per million tokens** (docs). astra: 10 in, 50 out. 6.1-sol: 2 and 10. 6.1-terra: 1 and 5. luna:
  0.10 and 0.50. About double above 272K tokens of input.
- **Tiers** (R5, x100's own reading, from the prices against Claude's). astra is the top tier, 6.1-sol the mid
  tier at Sonnet's price, 6.1-terra and luna below it. No benchmark was run to place them.

### Antigravity

Researched against `agy 1.5.14` and verified against `agy 1.5.26`, the tested version, on the local fake provider
(no model was called).

- **Run.** `agy acp --stdio --disable-telemetry --include-default-customizations=false` (plus
  `--dangerously-skip-permissions` when permissions are `AllowAll`). Speaks the Agent Client Protocol (ACP)
  as JSON-RPC 2.0 lines on stdin and stdout.
- **Handshake.** `initialize` (`protocolVersion: 1`, returns `agentInfo.version`), `authenticate`
  (`methodId: "gemini-api-key"`, API-key harness only), `session/new` (with `cwd`, `mcpServers`, and
  `_meta.antigravity.systemPrompt.append` for the stable instructions) or `session/resume` (with `sessionId`), then
  `session/set_config_option` for `model` and `thought_level` (`low`, `medium`, `high`, or `xhigh` when the
  model offers it; `Max` clamps to `high` on models that do not list `xhigh`).
- **Stream.** `session/update` notifications carry `agent_message_chunk` (text), `tool_call`, `tool_call_update`
  (completed/failed results for built-in tools), and `usage_update` (`used` and `size` for context fill).
  `session/prompt` finishes with `stopReason` (`end_turn` or `cancelled`) and `usage` (`inputTokens`,
  `outputTokens`, `thoughtTokens`, `cachedReadTokens`, `cachedWriteTokens`). `inputTokens` already excludes
  cached reads, and `thoughtTokens` are billed as output.
- **Further turns and stop.** Another `session/prompt` continues the session. `session/cancel` notification
  interrupts a running turn (`stopReason: "cancelled"`). Closing stdin or stopping kills the process group.
- **Session resume.** Persisting `conversations` and `brain` under a per-agent `session_dir` (symlinked into
  `$HOME/.gemini/antigravity-cli/`) lets a fresh `agy acp` process call `session/resume` and continue the
  conversation.
- **Compaction.** `session/prompt` with `/compact` compacts the conversation.
- **Permission hook.** Without `--dangerously-skip-permissions`, `agy` sends `session/request_permission`
  JSON-RPC requests with `toolCall` and `options` (`allow_once` / `reject_once`). The adapter forwards them to
  the daemon and auto-allows `mcp_x100_*` calls since the daemon gates its own tools.
- **MCP for one run.** Passed in `session/new` and `session/resume` as an HTTP MCP server (`name: "x100"`,
  `url`, `Authorization: Bearer <token>`), with `_meta.antigravity.eagerMcpServers: ["x100"]` in both. Tools are
  then declared to the model as `mcp_x100_<tool>` (with a required `toolSummary` argument injected by `agy`).
  `agy` 1.5.26 loads an ACP client's MCP servers lazily by default: the model is offered one `call_mcp_tool`
  (`ServerName`, `ToolName`, `Arguments`) and the system prompt lists x100's tools under "Lazy". A child's call to
  `mcp_x100_ping` then never reached the server either. The `eagerMcpServers` key, which `agy` reads on both
  methods, lists them under "Eager" and declares each tool. A resumed session without the key falls back to lazy,
  so it is sent on resume too. The key is in no changelog; it was found in the program's strings and checked
  against the fake provider.
- **Provider failures.** When Gemini returns an HTTP error (401, 403, 500, or exhausted 429 retries), `agy`
  emits an `agent_message_chunk` prefixed with `agent executor error:` carrying the HTTP status and RPC status
  (`UNAUTHENTICATED`, `PERMISSION_DENIED`, `RESOURCE_EXHAUSTED`, `INTERNAL`) before finishing `session/prompt`.
  The adapter detects that chunk and emits `ConnectionOutput::Failed` with `classify_antigravity`. In 1.5.14, 401,
  403 and 500 fail promptly, while 429 uses internal backoff before giving up. A `RESOURCE_EXHAUSTED` that
  reaches the adapter is a spent quota: it spends the account, since the next cheapest model is often on the
  same account (T-011). No raw line of a real one has been recorded; its fixture has the shape above and says
  so. That shape carries only the HTTP status, a message and the RPC status, with no quota id or retry delay
  to tell a per-minute quota from a daily one, and no reset. So the account is held for its backoff (owner,
  2026-11-28): two minutes after a first such limit, doubling on each repeat up to `limit_fallback` (an hour),
  and back to two minutes once a turn completes on the account. A per-minute quota costs minutes, and a spent
  daily quota still ends up held for the hour. A prompt over a Gemini model's window is a 400 `INVALID_ARGUMENT`
  whose message is "The input token count (N) exceeds the maximum number of tokens allowed (M)". x100 reads it
  as `Failure::PromptTooLong`. Its fixture is the documented wording in the chunk shape above, not a recording.
- **Quota notices.** A spent quota on a login is not an error: `agy` sends its own notice as the turn's ordinary
  assistant text, and the turn ends completed. Recorded on 2026-11-27, on claude-sonnet-5-5 and
  claude-opus-5-5: "⚠ Third-party quota reached. Please switch to Gemini models or upgrade your subscription to
  increase your limits. Resets in 126h29m45s." The delay was seen from "24m59s" to "130h21m34s". A turn whose
  whole text begins with the warning sign and says "quota reached" fails as a usage limit, with the reset
  read from the delay. A third-party quota holds back the account's non-Gemini models only: its window,
  "third-party", names them, and the login's Gemini models stay free, as the notice says. Whether the quota
  covers every non-Gemini model on the account, `agy` does not say; x100 takes it that it does, since one
  notice came on both Claude models.
- **Two harnesses.**
  - `Antigravity` (`HarnessKind::Antigravity`): uses `GEMINI_API_KEY` (sent as `X-Goog-Api-Key` to
    `generativelanguage.googleapis.com`, overridable via `GOOGLE_GEMINI_BASE_URL` for tests). Offers Gemini
    models (`gemini-4-neon` top, `gemini-4-hydrogen` mid, `gemini-3.8-flash` small).
  - `AntigravityLogin` (`HarnessKind::AntigravityLogin`): uses the builder's local Google login at
    `~/.gemini/antigravity-cli` (overridable via `--antigravity-login` or `X100_ANTIGRAVITY_LOGIN`). Each
    connection gets its own `HOME` and symlinks `antigravity-oauth-token` without x100 ever reading it. In a
    sandbox the link names that file bound alone; how `agy` rewrites it on a refresh was not seen, and a rename
    over it fails, when the connection's failure says to sign in to `agy` again outside x100. Also offers
    `gemini-4-argon` and hosted Claude models (`claude-opus-5-5`, `claude-sonnet-5-5`).
- **Isolation.** Each connection runs with `HOME=<connection_dir>/home` so `~/.gemini/GEMINI.md` and personal settings
  are never loaded, with telemetry and built-in customizations disabled. `agy` sends a background title request
  to `flash-lite`; `FakeProvider` answers it without consuming the test queue.

### Settled by M3 against a local fake provider

The real binaries, run with a dummy key and their base URL on localhost. No provider was called.

- Further turns keep context, and compaction on request works, for both.
- Stopping either leaves nothing in its process group, including a command running in Codex's PTY.
- The key reaches the provider as `x-api-key` (Claude Code) and `Authorization: Bearer` (Codex).
- Failures, with each harness's own retries set to 1. Claude Code: 401 `authentication_failed`, 429
  `rate_limit`, 500 and 529 `server_error`. Codex: 401 `httpConnectionFailed{401}`, 429
  `responseTooManyFailedAttempts{429}`, 500 `internalServerError`, 529 `httpConnectionFailed{529}`. So Codex is
  classified by the HTTP status inside the variant.
- Claude Code under `--bare` has only Bash, Edit and Read. Its reported cost matches the price table for
  Haiku 5.5.
- Codex on gpt-6-luna gives the model one free-form `exec` tool that runs JavaScript, through which it reaches
  commands, patches and MCP tools. It reports a window of 258,400 tokens.
- The model a turn runs on decides how Codex offers tools, so a fake provider's script is written for one model.
  Codex 0.171 on gpt-5.5 offers `exec_command`, `apply_patch` and a `tool_search` behind which the MCP tools
  wait, and refuses a free-form `exec` call. The daemon's real-program tests pick gpt-6-luna for the project lead in
  the chat, since a project may run every model a harness reports.
- Asking a program for its models (`model/list`, `initialize`, `agy models`) makes its home directory where it
  runs: `~/.codex`, `~/.claude`, `~/.gemini/antigravity-cli`. The daemon takes such a directory for a login, so
  it looks for each login first and asks a program with none in a home of its own under the data directory.
  `agy models` lists nothing without a login.

Still unknown: the certificate-authority settings (they need M11's proxy), reaping of stdio MCP children (x100
uses HTTP MCP), and everything on the paid list below.

### MCP, as each harness speaks it (seen by M6b)

Claude Code 2.1.322 speaks MCP `2026-07-28`, the version without `initialize`: it sends `server/discover`, then
`tools/list` and `tools/call`. Codex 0.167.1 speaks `2025-06-18` with `initialize`. Both send the bearer token
and accept plain JSON answers. The daemon serves both with the `rmcp` crate.

### ACP support

Claude Code and Codex do not speak ACP natively; adapters exist for both, not needed for v1. Antigravity
speaks ACP directly via `agy acp`.

### What only a real run settles

- **Free**, against a local fake provider that returns 401, 429, 500 and 529: how each harness reports each
  failure, that the placeholder key reaches the proxy, and that the proxy and authority settings are honoured.
- **Paid**, each under about a cent, on Haiku 5.5 and gpt-6-luna at low effort, about six runs per harness:
  two turns keep context; compaction on request; the permission hook (under `--bare` for Claude, with the
  sandbox off for Codex); an MCP tool call with a per-connection token; a clean stop with nothing left running;
  and M3's own check, the one-file edit.

## As terminal programs, on local logins (M3T)

Research for M3T, 2026-11-12. Both real programs ran in a pseudo-terminal against the fake provider, inside a
sandbox with no network, with dummy logins. No provider and no subscription was used.

In a terminal, both programs made a one-file edit, called a daemon tool over MCP with its bearer token, took a
second turn that kept context, compacted on `/compact`, and stopped with nothing left running.

### Claude Code in a terminal

- **Start.** `claude --model M --settings FILE --setting-sources "" --strict-mcp-config --mcp-config FILE
  --append-system-prompt-file PACK --permission-mode bypassPermissions "first prompt"`, with a clean
  environment and `DISABLE_AUTOUPDATER`, `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`, `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE=75`,
  `CLAUDE_CODE_MAX_RETRIES=1`, `CLAUDE_CODE_DISABLE_CLAUDE_MDS`, `CLAUDE_CODE_DISABLE_AUTO_MEMORY`. `--bare`
  cannot be used: it reads no subscription login. The stable instructions go in the appended system prompt
  (41 KB arrived whole in the original test). The first turn labels changing context separately from current input.
- **First-run screens** are avoided by seeding `.claude.json` in the config directory with
  `hasCompletedOnboarding`, a theme, and `hasTrustDialogAccepted` for the worktree. `settings` needs
  `skipDangerousModePermissionPrompt`.
- **A further turn.** One write of a bracketed paste, then Enter as a separate write about 250 ms later. A
  prompt typed mid-turn is queued. Esc interrupts.
- **Turn end.** The `Stop` hook, with the last message. `StopFailure` on an error, with a category
  (`rate_limit`, `authentication_failed`, `server_error`). An interrupt fires neither. Hooks can be of type
  `http`, so the daemon is the hook.
- **Background work.** Seen on 2.1.347 against the fake provider: a Bash call with `run_in_background` answers at
  once with `tool_response.backgroundTaskId` and `backgroundOutputPath`, and `Monitor` with `taskId`, `timeoutMs` and
  `persistent`. The `Stop` hook lists what still runs in `background_tasks`, each with `id`, `type` (`shell`,
  `monitor`), `command`, `description` and `status` (`running`), and nothing that says whether a monitor is
  persistent. A monitor's `id` is the `taskId` of its call. A persistent monitor (`persistent: true`, `timeoutMs`
  0) runs until the session ends; 2.1.347 against the fake provider dropped `persistent` from the input and gave
  the default `timeout_ms` of 300000. When the work ends, or a monitor prints a line or times out, Claude Code
  starts a turn of its own on a `<task-notification>`, with a `Stop` hook of its own. So x100 ends its turn only at
  a `Stop` with no running shell and no running monitor whose call said `persistent: false`, and with no pending
  `ScheduleWakeup` (its `delaySeconds` from the call's input, plus a 60 s margin, not yet passed). A `Stop` hook answered with
  `{"decision": "block", "reason": ...}` gives the reason to the model, and the next `Stop` says
  `stop_hook_active: true`. x100 uses it once per stop to ask about what still runs. Codex 0.177.4's
  app-server has no equivalent.
- **State on the terminal.** Claude asks `OSC 7501 ?`, and once the terminal answers it reports
  `state=idle|working|done|blocked|error` with a kind. This covers the interrupt and serves as a watchdog.
  Seen on 2.1.354: 10 to 80 ms after a `Stop` that lists running work it reports `state=working` with the
  message "1 monitor still running" or "1 shell still running". When it resumes, it reports `state=working` with
  no message.
- **A command that never returns.** `CLAUDE_CODE_AUTO_BACKGROUND_TIMEOUT_MS` moves a foreground command to the
  background after that time, whatever longer limit the model gave it. x100 sets two minutes in a terminal
  (`foreground_limit`), so an agent that starts a web server as an ordinary command gets its turn back. When the
  command ends the model is told, and a turn that would end while it runs is asked about it as above. Seen on
  2.1.354 for an ordinary command. In Code Mode a command inside a script gets a ten minute limit by default, and
  one of the two servers seen in benchmark builds ran there. The program describes the setting as shortening any
  command of the main agent, but that was not checked in Code Mode, which is not offered through the fake provider.
  Not set for the headless adapter, where it was not tried.
- **A line beside a result.** A `PostToolUse` or `PostToolUseFailure` hook answered with
  `hookSpecificOutput.additionalContext` puts that text next to the result the model reads, as 2.1.354 showed on the
  fake provider. x100 uses it for slow checks (`slow_checks.rs`): when a command of 30 seconds or more runs a script
  that already took that long in the same turn, the line gives the runs and their total time and asks for only the
  cases that show the fix. The time is the hook's `duration_ms`, which leaves out waiting for a permission. In Code
  Mode the commands run inside a script, so the line goes with the next result the model itself asked for. That part
  is checked on made-up hooks only, because Code Mode is not offered through the fake provider. A steer takes the
  same way: x100 gives it with the next result and counts it as read once the hook has taken the answer.
- **Usage.** On `Stop`, the rows added to the session file named in the hook carry each request's tokens. The
  status line command receives cumulative cost and context fill, but runs only now and then.
- **Tools.** HTTP MCP with a bearer header. In bypass mode the daemon's tools never prompt.
- **Gate.** A `PreToolUse` hook that denies reaches the model with its reason. A `PermissionRequest` hook can
  allow with no dialog drawn.
- **Stop.** SIGTERM or closing the terminal. Background commands run in sessions of their own, so stopping
  must use the sandbox's process namespace, not the process group.
- **Login.** On Linux, a file in the config directory, rewritten by rename when the token refreshes. On macOS,
  the Keychain, keyed to the config directory. A fresh config directory holding only a login file started as
  a subscriber. 2.1.332's writer, read from its code, falls back to writing the file in place when the rename
  fails with `EBUSY`, `EXDEV`, `EPERM` or `EEXIST`, so the file bound alone over a mount point still takes a
  refresh. It locks `.oauth_refresh.lock` inside the config directory and `<config directory>.lock` beside it,
  each a directory it makes and removes. Claude Code finds the Keychain through its home folder. A connection has a home
  of its own, so on macOS that home links to the `Library/Keychains` beside the login folder, and without the link it
  says it is not logged in (measured with 2.1.353). That serves a connection run without a sandbox. A sandboxed one cannot
  use the Keychain (#57).
- **Terminal.** Alternate screen, mouse and focus reporting, bracketed paste. It queries the terminal (device
  attributes, version, keyboard) and expects answers.
- **Claude Code's title request (2.1.337).** After a session's first prompt Claude Code asks the model for a
  title, with no tools and a prompt that starts with `<session>`. Read from 2.1.332's code, it sent that as a
  one-shot request that is not streamed, which `FakeProvider` answers without the queue. 2.1.337 streams it
  (seen at the provider), so it took the next reply of the queue, the one meant for the turn: a scripted tool
  call never arrived, and each Claude Code terminal test that opens with a prompt such as `Touch a file.`
  waited out its limit. A prompt of `say hello` drew no title request. `FakeProvider` now answers a streamed
  request with no tools that holds `<session>` and "Write the title in" with a title, and does not record it.
  A session named with `--name` makes no title request, but its name is drawn in the program's top rule, which
  `x100_client::chrome` does not match, so x100 does not name its sessions.

### Codex in a terminal

- **Preferred: the app-server with the real terminal attached.** The daemon runs `codex app-server --listen
  unix://PATH` on the builder's login and drives it with M3's JSON-RPC code. It starts `codex --remote
  unix://PATH` in the pseudo-terminal for the builder to watch. A second client that resumed the terminal's
  thread and started a turn got the structured events, and the terminal drew the turn. Not yet tried: the
  daemon creating the thread first and the terminal attaching to it.
- **Fallback: the terminal alone.** `codex --no-daemon --dangerously-bypass-approvals-and-sandbox "first
  prompt"` with a per-connection `CODEX_HOME`. The pack goes in `developer_instructions`. Hooks go in `hooks.json`,
  trusted by a hash in the config: `Stop`, `Interrupt`, and `PostModelRequest` with each request's tokens and
  its failure. There is no hook for a failed turn's end. It reports `OSC 7501` states unasked.
- **A further turn.** Paste, then Enter more than 120 ms later. Enter mid-turn steers the running turn.
- **Extra request.** The terminal asks the model for a thread title once per thread.
- **Login.** `auth.json` in `CODEX_HOME`, on macOS too, rewritten by rename on refresh. A read-only file fails.
  0.171 follows a link to `auth.json`, writes the new file beside the file it names and renames it over it, and
  locks `auth.json.lock` there too; a file bound alone fails with "Resource busy (os error 16)" (seen with
  `codex login --with-api-key` on a dummy file in bubblewrap, 2026-11-28). In a sandbox that is what x100 shows
  it, so a Codex terminal connection fails at its first refresh; the failure reads "Codex could not save its refreshed
  login inside the sandbox ... Run `codex login` outside x100 to sign in again, then say in Settings that you have
  logged in." How often 0.171 refreshes was not found in its program.
  With a ChatGPT login the terminal needs chatgpt.com reachable at start.
- **Compaction.** `/compact` works. Automatic compaction can only be pushed away with a high limit.

### What other tools do

- **herdr.** A terminal multiplexer. It types the agent's command into a shell, pastes prompts, and reads state
  from the screen and title.
- **Orca.** Terminals, with hooks that post to a local port and `OSC 7501` as the fallback. Trust entries are
  written ahead.
- **T3 Code.** No terminals for agents. Claude through the Agent SDK, Codex through `codex app-server`, both on
  the local login.

### Terms, as read on 2026-11-12

- **Anthropic.** Its legal page says third-party developers may not offer Claude.ai login in their own
  applications or collect, store or intermediate its credentials. It also says this does not prevent an end
  user from signing in to the unmodified Claude Code binary with their own subscription. So running the
  unmodified program on the builder's own login looks allowed; x100 reading or holding the token does not.
  Several automated sessions at once on one subscription is unclear, and the risk is throttling.
- **OpenAI.** Its app-server page says a local or open-source application using app-server authentication can
  continue to, and that it was never permitted for commercial or hosted services. Heavy automation is unclear.

### Corrected by M3T, which built the terminal adapters

- `SessionStart` never reaches an `http` hook, so readiness comes from `OSC 7501 idle`. The first turn is typed
  like the rest, not given as an argument.
- Claude's session file lags the `Stop` hook. The adapter re-reads it until the last message appears.
- The answer to Claude's `OSC 7501` probe must come before the device-attributes answer from the same read.
- `codex resume` refuses a thread not yet stored, so the adapter writes one note into the thread and names it
  before attaching the terminal. Naming it also stops the extra title request.
- Codex's terminal fetches an announcement from raw.githubusercontent.com at every start, with no setting to
  stop it.
- A terminal connection reaches the builder's login through a link, not a copy. In a sandbox, since 2026-11-28,
  its home links a directory of the agent's own into which only the builder's `.credentials.json` is bound
  (`make_home` in `crates/x100-harness/src/claude/terminal/mod.rs`), and its Codex home and Antigravity home link
  the token file, bound alone into such a directory (`crates/x100-harness/src/codex/terminal.rs`,
  `antigravity/mod.rs`); ARCHITECTURE's "What a sandbox shows of a login" says why. The M3T subagent's run on a maintainer's real
  logins started both programs with a link to the whole directory and no login screen (`docs/STATUS.md`, M3T);
  the narrower view started both on dummy logins (`x100d/tests/sandbox_real.rs`, `terminal.rs`). A token
  refresh through either, and many connections on one login at once, have not been observed.

### Open until a real login settles it

- **Sharing one login among many connections.** Both programs rewrite the login file when the token refreshes. A
  copy per connection would go stale when another connection refreshes, and a read-only mount breaks the rewrite, as a
  single-file mount does for Codex, whose sandboxed connections so fail at their first refresh. Claude Code takes a
  single-file mount (see its Login above). Connections on one
  Claude Code login share the lock beside their directories; they do not share a lock with the builder's own
  Claude Code, so a refresh by both in the same second is not ruled out. On macOS Claude's login is not a file
  at all. A real run settles it.
- Whether the proxy must pass each provider's login hosts untouched, since ending TLS there would show x100
  the token.
- The screens for a usage limit and an expired login. What is known of the first, from the owner's own logins
  in the week of 2026-11-17 and not from a run x100 made: Claude Code stops with "You've hit your 5-hour limit ·
  resets 11pm" or "You've hit your weekly limit · resets Nov 16, 11pm", in the machine's local time, and older
  versions with "Claude usage limit reached. Your limit will reset at 3pm". Whether the turn's `StopFailure`
  carries these words, a category, or neither, and whether Codex's `usageLimitExceeded` comes with its windows
  at 100%, a real login at its limit settles. The adapters read the words from the hook first and the screen
  second (`crates/x100-harness/src/limits.rs`). On the screen only a line that begins as Claude Code's own notice
  counts (`limits::limit_notice`), so a model's words about limits never end a turn as a usage limit. A start that
  never shows the prompt fails with the screen it showed; the thread's error item keeps only the first line.

### What a harness sends besides the work (2026-11-28)

Every connection x100 starts, in a terminal or headless, has its program's own switches for telemetry and other
non-essential traffic on, so nothing of it reaches the proxy for the builder to judge. The proxy still holds a
host no rule covers, and there is no rule that lets a telemetry host through: what sends anyway is seen.

- **Claude Code** (`claude::QUIET`): `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`, `DISABLE_TELEMETRY`, `DO_NOT_TRACK`
  (the three 2.1.332 checks for its "essential-traffic" and "no-telemetry" levels, which also stop its feature
  flags), `DISABLE_ERROR_REPORTING`, `CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY` and `DISABLE_AUTOUPDATER`. A project's
  setup may not set any of them. With them on, a `claude -p` with a dummy login, its proxy a logger that refused
  every tunnel, asked for `api.anthropic.com` alone (3 attempts), as it did without them (22 attempts while it
  retried); neither run reached the point where it sends telemetry, so what a working session sends with them on
  was not seen.
- **Codex** (the `config.toml` each connection gets): `check_for_update_on_startup = false`, `[analytics] enabled =
  false`, `[feedback] enabled = false`, and `[otel]` with `exporter`, `trace_exporter` and `metrics_exporter` all
  `"none"`, which 0.171 accepts (it refuses an unknown exporter by name).
- **Antigravity**: `agy acp --disable-telemetry`, its one switch for it.

What a harness sends anyway is listed by exact request in `Harness::telemetry` and dropped on that harness's connections'
proxy route alone, before the gate (`ARCHITECTURE.md`, "Gate"): Claude Code, `POST
http-intake.logs.us5.datadoghq.com/api/v2/logs`; Antigravity, `POST play.googleapis.com/log`; Codex, none seen. Only
what has been seen sent is listed, so another harness's telemetry or another site's host is held as before.

The builder denied a `POST http-intake.logs.us5.datadoghq.com` on 2026-11-28 (action `act_01M8HN7ZJZ8HE73HP6MDN6DZMS`,
12:03:56 CST). It was not a connection's: an agent ran the real `claude -p` by hand in its sandbox with a clean
environment and none of these variables, to check a login, seconds before. Anyone who runs a harness by hand in a
sandbox sets the same variables first.

### What each harness gives a thread (2026-12-03)

**decided (owner, 2026-12-03)** a run is read as a thread (`docs/ARCHITECTURE.md`, "Threads"). What each harness gives
it, as seen on Claude Code 2.1.333 against the fake provider (no model was called), Codex 0.171.0's generated schema
(`codex app-server generate-json-schema`) and `agy` 1.5.22's program and ACP traffic. Recorded sessions are in
`crates/x100-harness/tests/fixtures/claude-2.1.333-subagents` and `-stream-subagents`, each with the script that cleaned it.

- **Subagents and x100's tools, per harness (owner's item, 2026-12-03: a run's subagents can call the x100 tools,
  the `thread` search above all, and act with the parent run's permissions).** A native subagent holds no
  credential of its own: it reaches the x100 server through the parent's configured endpoint and bearer, so the daemon
  sees the parent run and applies the parent's run, task and reviewer scope to what it asks. Observed on the installed
  versions against a scripted provider, no model called:
  - Claude Code in a terminal (2.1.333): the `Agent` tool is offered, and a child's call to an x100 tool reached the
    parent's server with the parent's bearer (`claude_terminal.rs`, two subagents). Enabled.
  - Claude Code headless (2.1.333): x100 runs `--bare`, and with it the request omits `Agent` even when `--tools` names
    it and `--agents` defines a helper. Not possible without dropping `--bare`, which would load the user's hooks and
    plugins into a run that must be isolated. No native subagent starts; a subagent here is an x100 delegated run
    (`delegate`), which has its own endpoint and scope. Left disabled.
  - Codex (0.171): disabled with `[agents] enabled = false`. The RPC adapter ends the parent's turn on any
    `turn/completed`, so a child's completion would clear the parent's turn and its spend. Enabling it needs
    per-thread turn accounting and cancellation first. Whether a Codex child inherits the parent's MCP servers is not
    known: it was never run. Use a delegated x100 run.
  - Antigravity (`agy` 1.5.23): `invoke_subagent` is offered. A child type the model defines with `EnableMCPTools`
    reached the parent's server with the parent's bearer (`antigravity.rs`). Without that flag the child has no MCP
    tools, which the model chooses and ACP does not let x100 set. Enabled as the harness has it.
  Only a real run with a subscription login proves a real model chooses to call a child's tool and that the login's
  own limits hold; the fake harness proves the launch configuration and the daemon's scope.
- **Claude Code in a terminal: subagents.** `Agent` (named `Task` before) starts a subagent, in the background by default
  (`tool_response.status: "async_launched"`, with its `agentId`), so the connection's turn can end while a subagent goes on, and
  it starts a turn of its own to hear each report back (a `<task-notification>` row, then a `Stop` hook of its own).
  Under the session file `<dir>/<session>.jsonl`, each subagent has `<session>/subagents/agent-<id>.jsonl`, whose rows all say
  `isSidechain: true` and `agentId: <id>`, and `agent-<id>.meta.json`: `toolUseId` (the spawning call), `agentType`,
  `description`, `model`, and `finished` once it has, which turns false again if it is sent another message. Hooks:
  `SubagentStart` and `SubagentStop` (with `agent_id`, `agent_type`, `agent_transcript_path` and the last message);
  every other hook a subagent causes carries `agent_id` and `agent_type`, including its `PreToolUse`, `PostToolUse` and
  `StopFailure`; the spawning call's own `PostToolUse` carries `tool_response.agentId`. Before x100 read `agent_id`, a
  subagent's tool call was recorded as the connection's own, and a subagent's `StopFailure` failed the connection's turn (seen on the
  first run of this work). No hook order is promised: `SubagentStart` came both before and after the spawning call's
  `PostToolUse`. The session file also holds rows that are not messages (system prompt and request blobs under
  `attachment`, `api-request*`, `file-history-snapshot`); none is read. One request's content blocks are one row each, all
  with the request's message id, so a row's `uuid` is its identity. x100 adds `SubagentStart` and `SubagentStop` to the hooks
  it listens to.
- **Claude Code headless: subagents.** `assistant` and `user` messages of a subagent carry `parent_tool_use_id` (the spawning
  call) and `agent_id`; `system/task_started` has `tool_use_id`, `task_id` (the same as `agent_id`), `subagent_type`,
  `description` and `prompt`; `system/task_notification` has `status` and a `summary`; `task_progress` and `task_updated` say
  more. A turn's `result` totals the subagents' usage, and the parent starts further turns of its own, each with a `result`,
  when subagents report. With 2.1.333, the request to a scripted provider omitted Agent even when the adapter explicitly
  supplied `--tools Bash,Edit,Read,Agent` and an x100 helper via `--agents`. The adapter keeps `--bare` for
  isolation. A headless child therefore needs its own x100 delegated run. In the terminal the native Agent
  tool is available. With the installed CLI and a scripted provider, a child called the parent's authenticated
  x100 MCP server and received its reply. The transcript placed both on the child thread. Subscription logins
  have not been verified.
- **Thinking and full capture, per adapter (updated K3a/K3b, 2026-12-07).** Full reasoning and tool payloads that each harness exposes are captured into `thread_items` and redacted of credential values at the storage boundary (replacing the earlier summary-only rule). Claude Code (headless and terminal): `thinking` block text (never encrypted `redacted_thinking` blobs or signatures), tool calls and results, subagent lifecycles, and compaction boundaries. Codex: `reasoning` `summary` and plain `content` text when present, plus command, file change, and tool items. Antigravity: `agent_thought_chunk` text joined into one item per run of chunks, tool calls and results, and subagent boundaries. Unattributed subagent items (`agent:<id>`) and any capture gaps are recorded explicitly (`Partial::Unattributed`, `ItemBody::CaptureGap`) and never silently dropped. Each item has a source that the harness names (a session row's uuid, a message, item or call id) or, where it names none, one x100 counts, which carries the lease (`scope:<run>/<generation>:tag:n`), so a later lease of the same run that replays a resumed session stores and charges nothing twice. One conversion turns a harness's output into a thread item (`x100-harness/src/entry.rs`); the daemon and the adapters' replay tests both use it. A harness's model change mid-run is a `model_change` item, apart from the `connection_started` item that opens each lease. Codex shows a growing message, reasoning or command output at its first delta and then at most every 250 ms until it completes.
- **Codex.** x100 disables native agents. The RPC adapter handles `turn/completed` without checking the thread id.
  A child's completion could clear the parent's active turn and release its spend. Safe native support needs
  per-thread accounting and cancellation. Use an x100 delegated run meanwhile. The schema names the call
  (`collabAgentToolCall`, with `tool`, `prompt`, `receiverThreadIds`) and the thread of the sub-agent it starts, whose items
  would arrive tagged with their own thread id; x100 records the call and its answer only (`summary_only`) and does not read
  the child's items. Seen in the schema, not in a run.
- **Antigravity.** `agy` offers its model an `invoke_subagent` tool, and tools to define and manage subagents, in its
  request to the scripted provider. x100's ACP adapter sees no update of a child's: a subagent shows as the call and its result, which is the summary
  (`summary_only`, inferred from the tool name). ACP supplies the run's x100 endpoint and bearer on both
  session creation and resume. ACP exposes no child-specific MCP configuration or child tool inventory. With agy
  1.5.23 against the scripted provider, a subagent the model defined with `define_subagent` and `EnableMCPTools`
  set called the parent's x100 MCP server with the parent run's bearer, so it acts as the parent run (a test in
  `x100-harness/tests/antigravity.rs`). Whether a type has MCP tools is the model's choice in its definition;
  x100 cannot set it through ACP. A separately delegated x100 run gets its own endpoint.
- **Terminal-only interactions.** What a program draws and asks only on its screen (a trust dialog, a menu) is in no session
  file or hook. It stays in the raw terminal, `terminal.read`, and a thread says its connection has one.

### Usage windows (R9)

- **Claude Code** gives only its status line the login's windows: `rate_limits.five_hour` and
  `rate_limits.seven_day`, each `used_percentage` and `resets_at` in Unix seconds (seen on a Max login on
  2026-11-12). The terminal adapter records what the status line was last given and passes it on at every turn's
  end, and the daemon records it when it says something new. The status line runs only now and then, so the
  figure can be a turn old.
- **Codex** sends `account/rateLimits/updated` with `primary` and `secondary`, each `usedPercent`,
  `windowDurationMins` and `resetsAt` (one seven-day window on a ChatGPT business login on 2026-11-12). A window
  is named by its length: 300 minutes is "5-hour", 10080 "7-day".
- A key has no windows. x100 records a key's account only if a limit message reaches it.

Codex enables `image_generation` only for login connections. The installed CLI and account determine
whether `image_gen` is offered. Keyed connections disable the feature. The native agent tools stay off.
Delegation goes through x100 so the builder can see and steer the work. Tests use local endpoints and
a simulated subscription to check tool availability and inspect the request for native `spawn_agent`
without generating an image or contacting a provider.
