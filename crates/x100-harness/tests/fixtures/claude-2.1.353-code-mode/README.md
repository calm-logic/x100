# Claude Code 2.1.353: a Code Mode session with a resume

What the real `claude` 2.1.353 wrote and sent in Code Mode, started by x100's Claude terminal
harness with `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1` and the consent keys in its home. Made on
2026-12-19 on Sonnet 5.5 at low effort with the builder's own login, because Code Mode is not
offered through a gateway: with `ANTHROPIC_BASE_URL` set, as the fake provider needs, Claude Code
starts with the ordinary tools. A proxy in `HTTPS_PROXY` does not stop it. The MCP server was the
fake provider's, with its `ping` tool.

The first turn was told to write one script that runs `cat a.txt`, reads `b.txt` with `Read` and
calls `mcp__x100__ping`. The connection was then stopped and started again with `--resume` of the
same session, and the second turn was told to run `echo again` in one script. The session after
the resume used the REPL tool again, so a resume with the variable still set stays in Code Mode.

- `home/.claude/projects/-work/<session>.jsonl`: the session file. A model request is an
  `assistant` row with a real message id and usage: the REPL call, whose result says
  `(dispatched #1)`, and the closing text. Each call the script made is an `assistant` row with
  `isVirtual`, model `<synthetic>`, a uuid for message id, zero usage and a `tool_use` whose id is
  `repl_<uuid>`; its result is a `user` row with `isVirtual` and `turnCompanion` and empty content.
- `hooks.jsonl`: the payload of every hook x100 listens to, in the order they came. `PreToolUse`
  and `PostToolUse` come for the REPL call and for each call it made, the inner ones between the
  REPL's own. The REPL's `PostToolUse` carries `tool_response.result`, what the script returned.
  The inner results are in the hooks only.

The order of the hooks is not a promise: the three inner calls of the first script ran at once.

`clean.py` makes this directory from a recording: it keeps the message rows with the ids Claude
Code gave, drops every other kind of row, replaces the machine's paths, and stops if anything of
the machine or a login is left. The replay tests in `src/claude/terminal/code_mode_tests.rs` read
these files, and write the session file in the orders the real run did not happen to have.
`tests/real_logins.rs` has the ignored test that records the same shape again.
