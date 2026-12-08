"""Sends one message to a project's project lead through x100-mcp, as an outside agent would, with the
pick it is given: `python3 -I mcp-send.py X100_MCP SOCKET PROJECT MESSAGE [MODEL [EFFORT]]`."""
import json
import subprocess
import sys

mcp, socket, project, message = sys.argv[1:5]
args = {"project": project, "message": message}
if len(sys.argv) > 5:
    args["model"] = sys.argv[5]
if len(sys.argv) > 6:
    args["effort"] = sys.argv[6]
p = subprocess.Popen([mcp, "--socket", socket], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)


def ask(i, method, params):
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params}) + "\n")
    p.stdin.flush()
    while True:
        line = json.loads(p.stdout.readline())
        if line.get("id") == i:
            return line


ask(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                      "clientInfo": {"name": "capture", "version": "1"}})
p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
p.stdin.flush()
print(json.dumps(ask(2, "tools/call", {"name": "send", "arguments": args})["result"]))
p.stdin.close()
p.wait()
