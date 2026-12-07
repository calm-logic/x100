# Claude Code 2.1.333: a session with two subagents

What the real `claude` 2.1.333 wrote and sent when its model started two subagents at once with one
description (`look around`), the second slow to answer, and one of them ran a command. Made on
2026-12-03 by `claude_terminal.rs`'s `two_subagents` script against the fake provider on localhost:
no model was called, and the login was a dummy.

- `home/.claude/projects/-work/<session>.jsonl`: the session file. Rows of the model's thought
  (one of them sealed, `redacted_thinking`), its text, its two `Agent` calls and their
  `async_launched` results, and the notices it was given when each subagent finished.
- `home/.claude/projects/-work/<session>/subagents/agent-<id>.jsonl`: each subagent's rows, every
  one saying `isSidechain` and its `agentId`. `agent-<id>.meta.json` beside each names the call that
  spawned it (`toolUseId`), its kind, description and model, and `finished`.
- `hooks.jsonl`: the payload of every hook x100 listens to, in the order they came. The two
  `Agent` calls' `PostToolUse` hooks answer with each subagent's `agentId`. The hooks a subagent
  caused carry `agent_id`.

The order of the hooks is not a promise: the first run of this recording had `SubagentStart` before
and after the spawning call's `PostToolUse`.

`clean.py` makes this directory from a recording: it keeps the message rows and the meta files with
the ids Claude Code gave, drops every other kind of row (which hold its system prompt and request
bodies), replaces the machine's paths, and stops if anything of the machine or a login is left.
The replay tests in `src/claude/terminal/replay_tests.rs` read these files in orders the real run
did not happen to have.
