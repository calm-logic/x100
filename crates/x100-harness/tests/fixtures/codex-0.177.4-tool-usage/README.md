# Codex 0.177.4: an app-server run with reads, parallel commands and a compaction

The lines the real `codex app-server` 0.177.4 wrote to stdout in one connection, against the fake
provider on localhost: no model was called. `wire.jsonl` has the first turn, which read `notes.md` with
`cat`, then answered two commands from one response (`echo one && echo two` and
`echo "naïve café" | head -n 1`) and a text, then a compaction, then a turn with one more command.

- A command that only reads files arrives with `commandActions` of type `read`.
- Parallel commands of one response run one after the other, each with its own `item/started` and
  `item/completed`. Nothing names the response they came from. `thread/tokenUsage/updated` follows the
  last item of every response.
- The compaction is a `contextCompaction` item.

`tests/record_codex_usage.rs` makes the recording (`X100_RECORD_TO=file cargo test -p x100-harness
--test record_codex_usage -- --ignored`). The paths of its temporary folders are rewritten to `/work` and
`/state` with `sed`. The test is in `src/tool_usage_tests.rs`.
