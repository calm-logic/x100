"""Connects a harness account on a login through the daemon's protocol, as the app's Settings
does once its folder picker has a folder, for captures where no picker can open (an Xvfb with no
desktop). The daemon's build is read from its answer to a first hello.

Usage: connect_login.py SOCKET PROVIDER LOGIN_DIR [LABEL]   (PROVIDER e.g. antigravity)
"""
import json
import socket
import sys


def call(sock, reader, id_, method, params):
    sock.sendall((json.dumps({"jsonrpc": "2.0", "id": id_, "method": method, "params": params}) + "\n").encode())
    while True:
        message = json.loads(reader.readline())
        if message.get("id") == id_:
            return message


def connected(path):
    sock = socket.socket(socket.AF_UNIX)
    sock.connect(path)
    return sock, sock.makefile("r")


path, provider, login = sys.argv[1:4]
label = sys.argv[4] if len(sys.argv) > 4 else None
hello = {"build": "unknown", "client": "capture", "protocol": 3, "replace_if_idle": False}
sock, reader = connected(path)
answer = call(sock, reader, 1, "hello", hello)
sock.close()
if "error" in answer:
    hello["build"] = answer["error"]["data"]["build"]
sock, reader = connected(path)
answer = call(sock, reader, 1, "hello", hello)
assert "result" in answer, answer
params = {"provider": provider, "auth": {"login": {"dir": login}}}
if label:
    params["label"] = label
answer = call(sock, reader, 2, "harnesses.connect", params)
assert "result" in answer, answer
print(answer["result"]["harness"])
