#!/usr/bin/env python3
"""Cleans a recorded Claude Code 2.1.353 Code Mode session into this fixture.

    clean.py <recorded projects dir> <recorded hooks.jsonl> <fixture dir>

What was recorded: the real `claude` 2.1.353 ran in a pseudo-terminal under x100's Claude terminal
harness with Code Mode on (CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 and the consent keys in its home),
on Sonnet 5.5 with the builder's own login, and an x100 MCP server of two tools. Its first turn was
told to write one script that runs `cat a.txt`, reads b.txt with Read and calls the MCP tool `ping`.
The connection was then stopped and started again with `--resume` of the same session, and its
second turn was told to run `echo again` in one script. The payload of every hook x100 listens to
was written down as it came.

What is kept: the layout under the projects directory, the rows that are messages (`user` and
`assistant`) with the ids Claude Code gave them, and the hook payloads. What is dropped: every other
kind of row, which holds Claude Code's system prompt, the environment's description and its request
blobs. The machine's own paths are replaced, and the result is checked for anything that should not
be here.
"""
import json
import os
import re
import shutil
import sys

KEEP_ROWS = {"user", "assistant"}
KEEP_KEYS = {
    "type", "uuid", "parentUuid", "isSidechain", "message", "timestamp", "promptId",
    "sessionId", "version", "toolUseResult", "sourceToolAssistantUUID", "isMeta", "isVirtual",
    "turnCompanion",
}
SAMPLE_OTHER = {"mode"}


def main(projects, hooks, out):
    (slug,) = os.listdir(projects)
    temp = re.search(r"-tmp--tmp([A-Za-z0-9]+)-work", slug).group(1)
    base = os.path.join(projects, slug)

    def scrub(text):
        text = text.replace(f"/tmp/.tmp{temp}/connection-40/home", "/home/x100")
        text = text.replace(f"/tmp/.tmp{temp}/connection-41/home", "/home/x100")
        text = text.replace(f"/tmp/.tmp{temp}/work", "/work")
        text = text.replace(f"-tmp--tmp{temp}-work", "-work")
        text = text.replace(temp, "TEMP")
        return text

    def clean_rows(src, dst):
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        kept_other = set()
        with open(src) as f, open(dst, "w") as g:
            for line in f:
                row = json.loads(line)
                kind = row.get("type")
                if kind in KEEP_ROWS:
                    row = {k: v for k, v in row.items() if k in KEEP_KEYS}
                elif kind in SAMPLE_OTHER and kind not in kept_other:
                    kept_other.add(kind)
                else:
                    continue
                g.write(scrub(json.dumps(row, separators=(",", ":"))) + "\n")

    new_base = os.path.join(out, "home/.claude/projects/-work")
    if os.path.exists(os.path.join(out, "home")):
        shutil.rmtree(os.path.join(out, "home"))
    for root, _, files in os.walk(base):
        for name in files:
            src = os.path.join(root, name)
            dst = os.path.join(new_base, os.path.relpath(src, base))
            clean_rows(src, dst)

    with open(hooks) as f, open(os.path.join(out, "hooks.jsonl"), "w") as g:
        for line in f:
            g.write(scrub(json.dumps(json.loads(line), separators=(",", ":"))) + "\n")

    bad = [r"/home/ant", r"/home/[a-z]+/(?!x100)", r"sk-ant", r"oauth", r"\.tmp", r"claude-1000",
           r"@[a-z0-9-]+\.[a-z]", r"Bearer", r"x100-in", r"worktrees"]
    for root, _, files in os.walk(out):
        for name in files:
            if name in ("clean.py", "README.md"):
                continue
            text = open(os.path.join(root, name)).read()
            for pattern in bad:
                if re.search(pattern, text):
                    sys.exit(f"{name} still holds {pattern!r}")
    print("cleaned into", out)


if __name__ == "__main__":
    main(*sys.argv[1:4])
