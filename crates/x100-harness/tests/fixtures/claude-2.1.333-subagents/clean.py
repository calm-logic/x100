#!/usr/bin/env python3
"""Cleans a recorded Claude Code 2.1.333 session into this fixture.

    clean.py <recorded login dir> <recorded hooks.jsonl> <fixture dir>

What was recorded: the real `claude` 2.1.333 ran in a pseudo-terminal against the fake provider on
localhost (no model was called, no login of anyone's was used: the credentials were a dummy), told
to start two subagents with one description at once, the second slow to answer. The login
directory it wrote, and the payload of every hook x100 listens to, are what this reads.

What is kept: the layout under the login directory, the rows that are messages (`user` and
`assistant`) with the ids Claude Code gave them, the subagents' meta files whole, and the hook
payloads. What is dropped: every other kind of row, which holds Claude Code's system prompt, the
environment's description and its request blobs. The machine's own paths are replaced, and the
result is checked for anything that should not be here.
"""
import json
import os
import re
import shutil
import sys

KEEP_ROWS = {"user", "assistant"}
KEEP_KEYS = {
    "type", "uuid", "parentUuid", "isSidechain", "agentId", "message", "timestamp", "promptId",
    "sessionId", "version", "toolUseResult", "sourceToolAssistantUUID", "isMeta",
}
# A row kind Claude Code writes that a reader must pass over, kept once to prove it does.
SAMPLE_OTHER = {"mode"}


def main(login, hooks, out):
    projects = os.path.join(login, "projects")
    (slug,) = os.listdir(projects)
    temp = re.search(r"-tmp--tmp([A-Za-z0-9]+)-work", slug).group(1)
    base = os.path.join(projects, slug)

    def scrub(text):
        text = text.replace(f"/tmp/.tmp{temp}/driver-9/home", "/home/x100")
        text = text.replace(f"/tmp/.tmp{temp}/work", "/work")
        text = text.replace(f"-tmp--tmp{temp}-work", "-work")
        text = re.sub(r"/tmp/claude-\d+", "/tmp/claude", text)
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
            rel = os.path.relpath(src, base)
            dst = os.path.join(new_base, rel)
            if name.endswith(".jsonl"):
                clean_rows(src, dst)
            else:
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                with open(src) as f:
                    text = scrub(f.read())
                json.loads(text)
                with open(dst, "w") as g:
                    g.write(text)

    with open(hooks) as f, open(os.path.join(out, "hooks.jsonl"), "w") as g:
        for line in f:
            g.write(scrub(json.dumps(json.loads(line), separators=(",", ":"))) + "\n")

    # Nothing of the machine, the user or a login may be left.
    bad = [r"/home/ant", r"/home/[a-z]+/(?!x100)", r"sk-ant", r"oauth", r"\.tmp", r"claude-1000",
           r"@[a-z0-9-]+\.[a-z]", r"calmlogic", r"Bearer"]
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
