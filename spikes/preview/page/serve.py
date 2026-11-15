"""Serves index.html on 127.0.0.1 and appends each POST /event body to events.jsonl."""
import http.server
import pathlib
import sys
import time

HERE = pathlib.Path(__file__).parent
LOG = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else HERE / "events.jsonl"


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = (HERE / "index.html").read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        with LOG.open("a") as f:
            f.write(f'{{"recv": {int(time.time() * 1000)}, "event": {data.decode()}}}\n')
        self.send_response(204)
        self.end_headers()

    def log_message(self, *args):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
