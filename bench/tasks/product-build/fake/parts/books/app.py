"""Shelf. `PORT=<n> python3 app.py` serves it on 127.0.0.1 at that port.

Each module in `features/` adds routes to the API; `static/` holds the page.
"""

import importlib.util
import json
import os
import pathlib
import re
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = pathlib.Path(__file__).resolve().parent
TYPES = {".html": "text/html", ".js": "text/javascript", ".css": "text/css"}


class Problem(Exception):
    def __init__(self, status, message):
        super().__init__(message)
        self.status = status
        self.message = message


class Store:
    def __init__(self):
        self.lock = threading.Lock()
        self.books = {}
        self.next_id = 1

    def book(self, book_id):
        book = self.books.get(int(book_id))
        if book is None:
            raise Problem(404, "There is no such book.")
        return book


def load_routes(store):
    routes = []
    for path in sorted((ROOT / "features").glob("*.py")):
        spec = importlib.util.spec_from_file_location("features." + path.stem, path)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        for method, pattern, handler in module.routes(store, Problem):
            routes.append((method, re.compile("^" + pattern + "$"), handler))
    return routes


class Handler(BaseHTTPRequestHandler):
    def answer(self, status, body=None, kind="application/json"):
        data = b"" if body is None else body
        self.send_response(status)
        if data:
            self.send_header("Content-Type", kind + "; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def api(self, method):
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b""
        try:
            body = json.loads(raw) if raw else {}
        except ValueError:
            body = {}
        if not isinstance(body, dict):
            body = {}
        for verb, pattern, handler in self.server.routes:
            match = pattern.match(self.path.split("?")[0])
            if verb == method and match:
                try:
                    with self.server.store.lock:
                        status, out = handler(body, *match.groups())
                except Problem as p:
                    status, out = p.status, {"error": p.message}
                text = None if out is None else json.dumps(out).encode()
                return self.answer(status, text)
        self.answer(404, json.dumps({"error": "No such address."}).encode())

    def do_GET(self):
        if self.path.startswith("/api/"):
            return self.api("GET")
        name = "index.html" if self.path in ("/", "/index.html") else self.path.split("?")[0]
        if name.startswith("/static/"):
            name = name[len("/static/"):]
        path = (ROOT / "static" / name).resolve()
        if path.parent != (ROOT / "static").resolve() or not path.is_file():
            return self.answer(404, b"Not found", "text/plain")
        self.answer(200, path.read_bytes(), TYPES.get(path.suffix, "text/plain"))

    def do_POST(self):
        self.api("POST")

    def do_DELETE(self):
        self.api("DELETE")

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", int(os.environ["PORT"])), Handler)
    server.store = Store()
    server.routes = load_routes(server.store)
    server.serve_forever()
