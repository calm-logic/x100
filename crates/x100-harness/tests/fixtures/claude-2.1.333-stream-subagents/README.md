# Claude Code 2.1.333: a stream-json run with two subagents

The lines the real `claude -p --input-format stream-json --output-format stream-json --verbose`
2.1.333 wrote to stdout when its model started two subagents at once with one description
(`look around`), the second slow to answer, and one of them ran a command. Made on 2026-12-03 against
the fake provider on localhost: no model was called.

- A subagent's `assistant` and `user` messages carry `parent_tool_use_id`, the id of the tool call
  that spawned it, and `agent_id`.
- `system/task_started` names the call (`tool_use_id`), the subagent's id (`task_id`, the same as
  `agent_id`), its `subagent_type` and description. `system/task_notification` says how it ended.
- The parent's own `result` totals the usage of its subagents too, and comes before the late
  subagent's last message. The parent then starts turns of its own, one for each subagent's report.

x100's own stream adapter passes `--bare`, which leaves the program no `Agent` tool, so it starts no
subagents today. `clean.py` makes `stream.jsonl` from a recording. The test is in
`src/claude/stream.rs`.
