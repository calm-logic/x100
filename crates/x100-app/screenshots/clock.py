"""Moves the clock of a daemon started with --fake-clock forward while a scripted run goes on, so
what the run does is spread over time the way a real run's is: from START_MS, the time the daemon
was started on, `daemon.set_clock` by STEP_MS every INTERVAL seconds until the file STOP exists.

Usage: python3 -I clock.py SOCKET START_MS STEP_MS INTERVAL STOP
"""
import json
import os
import socket
import sys
import time

path, at, step, interval, stop = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), float(sys.argv[4]), sys.argv[5]
ids = iter(range(1, 1 << 30))


def connect():
    global s, reader
    s = socket.socket(socket.AF_UNIX)
    s.connect(path)
    reader = s.makefile("r")


def call(method, params):
    i = next(ids)
    s.sendall((json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n").encode())
    while True:
        line = json.loads(reader.readline())
        if line.get("id") == i:
            return line


# The daemon refuses a hello of another build with its welcome and hangs up; a second connection
# says hello with the build the welcome gave.
hello = {"client": "capture-clock", "protocol": 3, "build": "none", "replace_if_idle": False}
connect()
first = call("hello", hello)
if "error" in first:
    hello["build"] = first["error"]["data"]["build"]
    connect()
    welcome = call("hello", hello)
    if "error" in welcome:
        sys.exit(f"clock.py: the daemon refused the hello: {welcome['error']}")
while not os.path.exists(stop):
    at += step
    answer = call("daemon.set_clock", {"at": at})
    if "error" in answer:
        sys.exit(f"clock.py: {answer['error']}")
    time.sleep(interval)
