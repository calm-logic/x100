#!/usr/bin/env python3
"""Cleans a recorded Claude Code 2.1.333 stream-json run into this fixture.

    clean.py <recorded stdout lines> <fixture dir>

What was recorded: the real `claude -p --input-format stream-json --output-format stream-json
--verbose` 2.1.333 against the fake provider on localhost (no model was called; the key was a
dummy), told in one user message to start two subagents with one description at once, the second
slow to answer. Run without `--bare`, which x100's own stream adapter passes and which leaves the
program no `Agent` tool: x100's stream adapter does not start subagents today, and this is what the
stream says of them for when a harness it runs does.

Kept: every `assistant` and `user` message with the ids Claude Code gave, the `task_*` system
messages, and the fields of each `result` the adapter reads. Dropped: `system/init`, which holds
the machine's environment, skills and plugins, and every other kind of line.
"""
import json
import os
import re
import sys

KEEP_SYSTEM = {"task_started", "task_progress", "task_updated", "task_notification"}
RESULT_KEYS = {"type", "subtype", "is_error", "result", "total_cost_usd", "usage", "modelUsage",
               "session_id", "uuid", "terminal_reason", "num_turns", "stop_reason"}
DROP_KEYS = {"written_at", "run_id", "output_file"}


def main(src, out):
    temp = None
    lines = [json.loads(l) for l in open(src) if l.strip()]
    for d in lines:
        m = re.search(r"/tmp/\.tmp([A-Za-z0-9]+)", json.dumps(d))
        if m:
            temp = m.group(1)
            break

    def scrub(text):
        if temp:
            text = text.replace(f"-tmp--tmp{temp}-work", "-work").replace(temp, "TEMP")
        text = re.sub(r"/tmp/claude-\d+", "/tmp/claude", text)
        text = re.sub(r"/tmp/\.tmpTEMP/work", "/work", text)
        return text

    os.makedirs(out, exist_ok=True)
    kept = []
    for d in lines:
        kind = d.get("type")
        if kind in ("assistant", "user"):
            d = {k: v for k, v in d.items() if k not in DROP_KEYS}
        elif kind == "system" and d.get("subtype") in KEEP_SYSTEM:
            d = {k: v for k, v in d.items() if k not in DROP_KEYS}
        elif kind == "result":
            d = {k: v for k, v in d.items() if k in RESULT_KEYS}
        else:
            continue
        kept.append(scrub(json.dumps(d, separators=(",", ":"))))
    with open(os.path.join(out, "stream.jsonl"), "w") as g:
        g.write("\n".join(kept) + "\n")
    text = "\n".join(kept)
    for pattern in [r"/home/ant", r"sk-ant", r"\.tmp", r"claude-1000", r"Bearer", r"@[a-z0-9-]+\.[a-z]"]:
        if re.search(pattern, text):
            sys.exit(f"the fixture still holds {pattern!r}")
    print(len(kept), "lines into", out)


if __name__ == "__main__":
    main(*sys.argv[1:3])
