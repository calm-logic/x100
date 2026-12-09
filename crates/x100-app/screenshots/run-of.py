"""Prints the id of the newest run of the agent with a given name, from the daemon's `runs.list`, for a
capture that has the project lead reuse it: `python3 -I run-of.py SOCKET PROJECT NAME`."""
import json
import socket
import sys


def connect():
    sock = socket.socket(socket.AF_UNIX)
    sock.connect(sys.argv[1])
    return sock.makefile("rw")


def ask(f, i, method, params):
    f.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n")
    f.flush()
    while True:
        line = json.loads(f.readline())
        if line.get("id") == i:
            return line


hello = {"build": "capture", "client": "capture", "protocol": 3, "replace_if_idle": False}
f = connect()
answer = ask(f, 1, "hello", hello)
if "error" in answer:
    welcome = answer["error"]["data"]
    hello.update(build=welcome["build"], protocol=welcome["protocol"])
    f = connect()
    answer = ask(f, 1, "hello", hello)
runs = ask(f, 2, "runs.list", {"project": sys.argv[2]})["result"]["runs"]
named = [r for r in runs if r["name"] == sys.argv[3]]
if not named:
    sys.exit(f"no run of {sys.argv[3]}")
print(max(named, key=lambda r: r["opened"])["run"]["id"])
