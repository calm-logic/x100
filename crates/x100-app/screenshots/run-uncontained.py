"""Turns the daemon's `run_without_sandbox` setting on, over its socket, for a capture whose connections are
the fake harness: `python3 -I run-uncontained.py SOCKET`. Where no sandbox can be made, such as under
WSL, no connection would start otherwise. The daemon refuses a hello from another build and gives its
own in the error, which is what this one sends next."""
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
    # Refused, and the connection closed: say hello again with the build the daemon gave.
    welcome = answer["error"]["data"]
    hello.update(build=welcome["build"], protocol=welcome["protocol"])
    f = connect()
    answer = ask(f, 1, "hello", hello)
answer = ask(f, 2, "daemon.set_setting", {"setting": {"run_without_sandbox": True}})
sys.exit(0 if "result" in answer else f"refused: {answer}")
