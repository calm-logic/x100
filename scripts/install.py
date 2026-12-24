#!/usr/bin/env python3
import argparse
import contextlib
import errno
import filecmp
import fcntl
import itertools
import json
import os
import pathlib
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time

WHAT = """Install x100 from this repository, and put the last working build back if the new one does not start.

install.py            build a commit, try it on a copy of the data, then install it
install.py restore    put back the build the last install replaced

On WSL it also builds and installs the Windows app. It never changes the data: each saved build has a copy of it."""
HOME = pathlib.Path.home()
SHARE = pathlib.Path(os.environ.get("XDG_DATA_HOME") or HOME / ".local/share")
CACHE = pathlib.Path(os.environ.get("XDG_CACHE_HOME") or HOME / ".cache")
PROGRAMS = ["x100", "x100d-sandbox", "x100d-fake-harness", "x100-app", "x100-orchestrate", "x100-mcp", "x100-preview", "x100d"]
CRATES = ["x100d", "x100-orchestrate", "x100-tui", "x100-app", "x100-mcp"]
WINDOWS_PROGRAMS = ["x100.exe", "x100-preview.exe", "x100-app.exe"]
KEPT_ROWS = {
    "events": "a.seq = b.seq AND a.at = b.at AND a.by = b.by AND a.event = b.event",
    "thread_items": "a.id = b.id AND a.item_id = b.item_id",
    "terminal": "a.lease = b.lease AND a.pos = b.pos AND a.chunk = b.chunk",
}
VERSIONS_KEPT = 3
START_WITHIN = 90
SILENCES_TO_START_IN = 5
WINDOWS_ANSWERS_WITHIN = 120
CHECKS_OF_THE_LIVE_DATA = 5


class Refused(Exception):
    pass


def say(text):
    print(text, flush=True)


def run(*command, **options):
    return subprocess.run([str(c) for c in command], check=True, **options)


def output(*command, **options):
    return run(*command, stdout=subprocess.PIPE, text=True, **options).stdout.strip()


def place(source, target):
    part = target.with_name(target.name + ".new")
    shutil.copy2(source, part)
    part.replace(target)


def write(path, text):
    part = path.with_name(path.name + ".new")
    part.write_text(text)
    part.replace(path)


def is_a_daemon(pid):
    try:
        return pathlib.Path(os.readlink(f"/proc/{pid}/exe")).name.startswith("x100d")
    except OSError:
        return False


class Daemon:
    def __init__(self, data, answers_within=20):
        self.data = data
        self.answers_within = answers_within
        self.socket = data / "x100d.sock"

    def pid(self):
        try:
            pid = int((self.data / "x100d.pid").read_text())
        except (OSError, ValueError):
            return None
        return pid if is_a_daemon(pid) else None

    def holder(self):
        try:
            lock = (self.data / "daemon.lock").stat().st_ino
        except OSError:
            return None
        for line in pathlib.Path("/proc/locks").read_text().splitlines():
            words = line.split()
            if "->" in words or int(words[5].rsplit(":", 1)[1]) != lock:
                continue
            if is_a_daemon(words[4]):
                return int(words[4])
        return None

    def starting(self):
        if self.holder() is None:
            return False
        try:
            with self._connected():
                return False
        except (FileNotFoundError, ConnectionRefusedError):
            return True
        except OSError:
            return False

    def arguments(self):
        pid = self.pid()
        if pid is None:
            return []
        words = pathlib.Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")[1:-1]
        words = [os.fsdecode(w) for w in words]
        if "--upgraded-from" in words:
            at = words.index("--upgraded-from")
            del words[at : at + 2]
        return words

    def runs(self, program):
        return self._is(self.pid(), program)

    @staticmethod
    def _is(pid, program):
        if pid is None:
            return False
        try:
            return filecmp.cmp(f"/proc/{pid}/exe", program, shallow=False)
        except OSError:
            return False

    def projects(self):
        hello = {"build": "install", "client": "install", "protocol": 0, "replace_if_idle": False}
        with self._connected() as wire:
            answer = self._ask(wire, "hello", hello)
            if "error" not in answer:
                return self._listed(wire)
        welcome = answer["error"].get("data") or {}
        hello.update(build=welcome["build"], protocol=welcome["protocol"])
        with self._connected() as wire:
            self._ask(wire, "hello", hello)
            return self._listed(wire)

    def _listed(self, wire):
        return {p["project"] for p in self._ask(wire, "projects.list", {})["result"]["projects"]}

    @contextlib.contextmanager
    def _connected(self):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(self.answers_within)
            s.connect(str(self.socket))
            with s.makefile("rw") as wire:
                yield wire

    @staticmethod
    def _ask(wire, method, params):
        wire.write(json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}) + "\n")
        wire.flush()
        for line in wire:
            answer = json.loads(line)
            if answer.get("id") == 1:
                return answer
        raise ConnectionError("the daemon closed the connection")

    def answers(self):
        try:
            return self.projects()
        except (OSError, KeyError, ValueError):
            return None

    def stuck(self, program):
        pid = self.holder()
        return pid if self._is(pid, program) and self.answers() is None else None

    def start(self, program, arguments):
        environment = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "CODEX"))}
        environment["X100_DATA_DIR"] = str(self.data)
        scope = ["systemd-run", "--user", "--scope", "--quiet", "--collect"]
        usable = shutil.which(scope[0]) and subprocess.run([*scope, "true"], capture_output=True).returncode == 0
        self.data.mkdir(parents=True, exist_ok=True)
        with open(self.data / "x100d.log", "ab") as log:
            return subprocess.Popen(
                [*(scope if usable else []), str(program), *arguments],
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=log,
                env=environment,
                cwd=self.data,
                start_new_session=True,
            )


def databases(data):
    return [p for p in [data / "daemon.sqlite", *sorted(data.glob("projects/*/store.sqlite"))] if p.is_file()]


def projects_in(data):
    return {p.parent.name for p in data.glob("projects/*/store.sqlite")}


def read_only(path):
    return contextlib.closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=20))


def copy_databases(data, to):
    for source in databases(data):
        target = to / source.relative_to(data)
        target.parent.mkdir(parents=True, exist_ok=True)
        with read_only(source) as db, contextlib.closing(sqlite3.connect(target)) as copy:
            db.execute("BEGIN")
            db.execute("SELECT count(*) FROM sqlite_master").fetchone()
            db.backup(copy)
            if copy.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
                raise Refused(f"the copy of {source.name} is damaged")


def missing_rows(before, now):
    missing = 0
    for old in databases(before):
        new = now / old.relative_to(before)
        if not new.is_file():
            continue
        with read_only(new) as db:
            db.execute("ATTACH DATABASE ? AS original", (old.as_uri() + "?mode=ro",))
            tables = {name for (name,) in db.execute("SELECT name FROM original.sqlite_master WHERE type = 'table'")}
            for table in tables & KEPT_ROWS.keys():
                missing += db.execute(
                    f"SELECT count(*) FROM original.{table} a WHERE NOT EXISTS "
                    f"(SELECT 1 FROM main.{table} b WHERE {KEPT_ROWS[table]})"
                ).fetchone()[0]
    return missing


def event_count(data):
    total = 0
    for path in databases(data):
        with read_only(path) as db:
            total += db.execute("SELECT count(*) FROM events").fetchone()[0]
    return total


class Windows:
    def __init__(self):
        self.interop = self._live_interop()
        say_folder = "[Console]::Write($env:LOCALAPPDATA + '|' + $env:USERPROFILE)"
        local, profile = self.shell(say_folder).split("|")
        self.folder = self._here(local) / "Programs/x100"
        self.folder.mkdir(parents=True, exist_ok=True)
        self.build = self._here(profile) / "x100"

    @staticmethod
    def present():
        return shutil.which("powershell.exe") is not None and pathlib.Path("/run/WSL").is_dir()

    @staticmethod
    def _live_interop():
        sockets = sorted(pathlib.Path("/run/WSL").glob("*_interop"), key=lambda p: p.lstat().st_mtime)
        given = os.environ.get("WSL_INTEROP")
        for path in [given, *map(str, reversed(sockets))]:
            if not path or not os.path.exists(path):
                continue
            environment = {**os.environ, "WSL_INTEROP": path}
            try:
                run("cmd.exe", "/d", "/c", "exit 0", env=environment, timeout=15, cwd="/mnt/c", capture_output=True)
                return environment
            except (OSError, subprocess.SubprocessError):
                continue
        raise Refused("Windows does not answer from this shell, so its app cannot be installed")

    @staticmethod
    def _here(path):
        return pathlib.Path(output("wslpath", "-u", path))

    @staticmethod
    def _quoted(path):
        return "'" + output("wslpath", "-w", path).replace("'", "''") + "'"

    def shell(self, script, call=output, timeout=WINDOWS_ANSWERS_WITHIN):
        return call(
            *("powershell.exe", "-NoProfile", "-NonInteractive", "-Command"),
            "$ErrorActionPreference = 'Stop'\n" + script,
            env=self.interop,
            cwd="/mnt/c",
            stdin=subprocess.DEVNULL,
            timeout=timeout,
        )

    def make(self, source, to):
        self.build.mkdir(exist_ok=True)
        same = ["rsync", "-rt", "--no-perms", "--no-owner", "--no-group", "--modify-window=2"]
        run(*same, *(source / f for f in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"]), f"{self.build}/")
        run(*same, "--delete", f"{source}/crates/", f"{self.build}/crates/")
        self.shell(
            f"Set-Location -LiteralPath {self._quoted(self.build)}\n"
            "$ErrorActionPreference = 'Continue'\n"
            "cargo build --locked --release --jobs 6 -p x100-app -p x100-tui\n"
            "if ($LASTEXITCODE) { exit $LASTEXITCODE }\n"
            "cargo build --locked --release --jobs 6 -p x100-preview --features webview2\n"
            "exit $LASTEXITCODE",
            run,
            timeout=None,
        )
        for name in WINDOWS_PROGRAMS:
            shutil.copy2(self.build / "target/release" / name, to / name)
        shutil.copy2(source / "crates/x100-app/assets/x100.ico", to / "x100.ico")

    def save(self, to):
        for path in self.folder.glob("x100*"):
            if path.suffix in (".exe", ".ico"):
                shutil.copy2(path, to / path.name)

    def close(self):
        closed = self.shell(
            f"$exe = Join-Path {self._quoted(self.folder)} 'x100-app.exe'\n"
            "$open = @(Get-Process x100-app -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe })\n"
            "foreach ($app in $open) {\n"
            "  if (!$app.CloseMainWindow() -or !$app.WaitForExit(20000)) { throw 'the x100 window did not close' }\n"
            "}\n"
            "[Console]::Write($open.Count)"
        )
        return closed != "0"

    def put(self, files):
        for source in sorted(files.iterdir()):
            place(source, self.folder / source.name)
        for name in WINDOWS_PROGRAMS:
            if not (files / name).is_file():
                (self.folder / name).unlink(missing_ok=True)
        self.shell(
            f"$app = Join-Path {self._quoted(self.folder)} 'x100-app.exe'\n"
            "$menu = Join-Path $env:APPDATA 'Microsoft\\Windows\\Start Menu\\Programs\\x100.lnk'\n"
            "$link = (New-Object -ComObject WScript.Shell).CreateShortcut($menu)\n"
            "$link.TargetPath = $app\n"
            "$link.WorkingDirectory = $env:USERPROFILE\n"
            "$link.IconLocation = $app + ',0'\n"
            "$link.Save()"
        )

    def open(self):
        try:
            self.shell(f"Start-Process -FilePath (Join-Path {self._quoted(self.folder)} 'x100-app.exe')", run)
        except subprocess.SubprocessError:
            say("The x100 window did not open again: open it from the Start menu")


class Installer:
    def __init__(self, options):
        self.programs = options.programs
        self.daemon = Daemon(options.data, min(20, options.silence))
        self.state = options.state
        self.versions = self.state / "versions"
        self.unfinished = self.state / "unfinished"
        self.replaced = self.state / "replaced"
        self.windows = Windows() if options.windows and Windows.present() else None
        self.wait = options.wait
        self.silence = options.silence
        self.host_tests = options.host_tests

    def live(self):
        return self.programs / "x100d"

    def install(self, commit, built):
        self.versions.mkdir(parents=True, exist_ok=True, mode=0o700)
        place(pathlib.Path(__file__), self.state / "install.py")
        self._undo_an_interrupted_install()
        with self._folder("new-") as new:
            self._collect(commit, built, new)
            before = self._save(commit)
            problem = self._problem_on_a_copy(new / "here", before / "data")
            if problem:
                shutil.rmtree(before)
                raise Refused(f"the new daemon {problem}\nNothing was installed.")
            self._swap(new, before)
        self._forget_old_versions()
        say(f"INSTALLED {commit}")

    def restore(self):
        before = self._named_in(self.unfinished) or self._named_in(self.replaced)
        if before is None:
            raise Refused("no install is left to take back")
        self._put_back(before)

    @staticmethod
    def _named_in(record):
        if not record.is_file():
            return None
        saved = pathlib.Path(record.read_text())
        return saved if (saved / "arguments.json").is_file() else None

    def _undo_an_interrupted_install(self):
        for left in [*self.state.glob("new-*"), *self.state.glob("now-*"), *self.state.glob("saving-*")]:
            shutil.rmtree(left)
        before = self._named_in(self.unfinished)
        if before is None:
            return
        say("The last install was interrupted, so the build it replaced goes back first")
        try:
            self._put_back(before)
        except Refused as failure:
            say(f"It did not go back: {failure}")

    @contextlib.contextmanager
    def _folder(self, prefix):
        with tempfile.TemporaryDirectory(prefix=prefix, dir=self.state) as folder:
            yield pathlib.Path(folder)

    def _collect(self, commit, built, to):
        (to / "here").mkdir()
        (to / "windows").mkdir()
        source = built or self._build(commit, to)
        for name in PROGRAMS:
            if (source / name).is_file():
                shutil.copy2(source / name, to / "here" / name)
        if not (to / "here/x100d").is_file():
            raise Refused(f"no x100d was built in {source}")

    def _build(self, commit, to):
        checkout = self._checkout(commit)
        if self.host_tests:
            self._test(checkout)
        say(f"Building {commit}")
        built = CACHE / "x100-install/target/release"
        environment = {**os.environ, "CARGO_TARGET_DIR": str(built.parent)}
        crates = [word for crate in CRATES for word in ("-p", crate)]
        run("cargo", "build", "--locked", "--release", *crates, cwd=checkout, env=environment)
        (built / "x100-preview").unlink(missing_ok=True)
        if subprocess.run(["pkg-config", "--exists", "webkit2gtk-4.1"], capture_output=True).returncode == 0:
            preview = ["-p", "x100-preview", "--features", "webkit"]
            run("cargo", "build", "--locked", "--release", *preview, cwd=checkout, env=environment)
        if self.windows:
            say("Building the Windows app")
            self.windows.make(checkout, to / "windows")
        return built

    @staticmethod
    def _test(checkout):
        say("Running the tests that only this machine can run")
        environment = {**os.environ, "CARGO_INCREMENTAL": "0", "CARGO_PROFILE_DEV_DEBUG": "0"}
        run("cargo", "build", "--workspace", "--locked", cwd=checkout, env=environment)
        run("scripts/test.sh", "host", cwd=checkout, env=environment)

    @staticmethod
    def _checkout(commit):
        repository = pathlib.Path(__file__).resolve().parent.parent
        checkout = CACHE / "x100-install/source"
        if not (checkout / ".git").exists():
            checkout.parent.mkdir(parents=True, exist_ok=True)
            run("git", "init", "--quiet", checkout)
        run("git", "fetch", "--quiet", "--depth=1", repository.as_uri(), commit, cwd=checkout)
        run("git", "-c", "core.hooksPath=/dev/null", "checkout", "--quiet", "--force", "--detach", commit, cwd=checkout)
        return checkout

    def _save(self, commit):
        worked = self._named_in(self.unfinished)
        if worked is None and self.daemon.pid() and not self.daemon.runs(self.live()):
            raise Refused("the running daemon is not the installed build, so there is no build known to work to save")
        saving = pathlib.Path(tempfile.mkdtemp(prefix="saving-", dir=self.state))
        if worked:
            for part in ["here", "windows"]:
                shutil.copytree(worked / part, saving / part)
            shutil.copy2(worked / "arguments.json", saving)
        else:
            self._save_the_installed_build(saving)
        (saving / "data").mkdir()
        copy_databases(self.daemon.data, saving / "data")
        before = self._move_saved(saving, commit)
        say(f"Saved the installed build and {event_count(before / 'data')} events in {before}")
        return before

    def _move_saved(self, saving, commit):
        now = time.time_ns()
        stamp = time.strftime("%Y%m%d-%H%M%S", time.localtime(now // 1_000_000_000))
        base = f"{stamp}-{now % 1_000_000_000:09d}"
        for n in itertools.count():
            target = self.versions / f"{base}-{n:04d}-before-{commit[:12]}"
            try:
                return saving.rename(target)
            except OSError as error:
                if error.errno not in (errno.EEXIST, errno.ENOTEMPTY):
                    raise

    def _save_the_installed_build(self, saving):
        for part in ["here", "windows"]:
            (saving / part).mkdir()
        for name in PROGRAMS:
            if (self.programs / name).is_file():
                shutil.copy2(self.programs / name, saving / "here" / name)
        if self.windows:
            self.windows.save(saving / "windows")
        (saving / "arguments.json").write_text(json.dumps(self.daemon.arguments()))

    def _problem_on_a_copy(self, programs, saved):
        if not databases(saved):
            return say("Not tried on a copy: there is no data yet")
        with tempfile.TemporaryDirectory(prefix="x100-try-") as folder:
            trial = pathlib.Path(folder)
            shutil.copytree(saved, trial / "data")
            for part in ["home", "scripts", "projects"]:
                (trial / part).mkdir()
            (trial / "scripts/fake.toml").write_text(
                '[harness]\nname = "fake-install"\n\n[[model]]\nmodel = "fake"\ncontext_window = 200000\n'
                'efforts = ["low"]\nprice = { input = 1.0, output = 1.0 }\n\n'
                '[[turn]]\nrepeat = true\nsteps = [{ text = "ok" }]\n'
            )
            system = [w for d in ["/usr", "/lib", "/lib64", "/bin", "/sbin", "/etc"] for w in ("--ro-bind-try", d, d)]
            with open(trial / "x100d.log", "wb") as log:
                process = subprocess.Popen(
                    ["bwrap", "--die-with-parent", "--unshare-net", "--unshare-pid", "--new-session", *system]
                    + ["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--bind", folder, folder]
                    + ["--ro-bind", str(programs), "/new", "--clearenv", "--setenv", "HOME", f"{folder}/home"]
                    + ["--setenv", "PATH", "/usr/bin:/bin", "--setenv", "X100_NO_KEYCHAIN", "1", "--"]
                    + ["/new/x100d", "--data-dir", f"{folder}/data", "--projects-root", f"{folder}/projects"]
                    + ["--scripts-dir", f"{folder}/scripts", "--fake-harness", "/new/x100d-fake-harness"]
                    + ["--fake-clock", str(int(time.time() * 1000))],
                    stdout=log,
                    stderr=log,
                )
            try:
                found = self._answer_of(Daemon(trial / "data"), process)
            finally:
                process.terminate()
                process.wait()
            if found is None:
                tail = (trial / "x100d.log").read_text(errors="replace")[-2000:]
                return f"did not start on a copy of the data:\n{tail}"
            absent = (self.daemon.answers() or set()) & (projects_in(saved) - found)
            absent |= projects_in(saved) - projects_in(trial / "data")
            missing = missing_rows(saved, trial / "data")
            if absent or missing:
                return f"dropped {len(absent)} projects and {missing} stored rows of a copy of the data"
            say(f"A daemon of that build opened a copy of {len(found)} projects and kept every row")

    @staticmethod
    def _answer_of(daemon, process):
        until = time.monotonic() + START_WITHIN
        while time.monotonic() < until and process.poll() is None:
            found = daemon.answers()
            if found is not None:
                return found
            time.sleep(0.2)
        return None

    @contextlib.contextmanager
    def _window_closed(self):
        was_open = self.windows.close() if self.windows else False
        try:
            yield
        finally:
            if was_open:
                self.windows.open()

    def _swap(self, new, before):
        known = self.daemon.answers() or set()
        with self._window_closed():
            write(self.unfinished, str(before))
            try:
                self._put(new)
                self._until_it_runs(before)
                self._check_the_live_data(before, known)
            except BaseException as failure:
                say(f"The new build did not come up: {failure}")
                self._put_back(before)
                raise
            write(self.replaced, str(before))
            self.unfinished.unlink()

    def _check_the_live_data(self, before, known):
        for left in reversed(range(CHECKS_OF_THE_LIVE_DATA)):
            try:
                absent = (known - self.daemon.projects()) & projects_in(self.daemon.data)
                missing = missing_rows(before / "data", self.daemon.data)
                if not absent and not missing:
                    return
                problem = f"{len(absent)} projects and {missing} stored rows are gone; a copy is in {before}"
            except (OSError, KeyError, ValueError, sqlite3.Error) as failure:
                problem = f"the live data could not be checked: {failure}"
            if left:
                time.sleep(2)
        raise Refused(problem)

    def _put(self, version):
        self.programs.mkdir(parents=True, exist_ok=True)
        for name in PROGRAMS:
            if (version / "here" / name).is_file():
                place(version / "here" / name, self.programs / name)
            else:
                (self.programs / name).unlink(missing_ok=True)
        if self.windows and any((version / "windows").iterdir()):
            self.windows.put(version / "windows")

    def _until_it_runs(self, before, again=False):
        arguments = json.loads((before / "arguments.json").read_text())
        started = None
        if self.daemon.pid() is None:
            started = self.daemon.start(self.live(), arguments)
        elif not self.daemon.runs(self.live()):
            say("Waiting for the running daemon to move onto the installed build between turns")
        until = time.monotonic() + self.wait
        answered = time.monotonic()
        starting = None
        while time.monotonic() < until:
            if self.daemon.answers() is not None:
                answered = time.monotonic()
                starting = None
                if self.daemon.runs(self.live()):
                    return say(f"The installed daemon runs (pid {self.daemon.pid()})")
            elif self._starts(started):
                answered = time.monotonic()
                starting = starting or answered
                if answered - starting > self.silence * SILENCES_TO_START_IN:
                    raise Refused(f"the daemon was still starting after {answered - starting:.0f} seconds")
            elif time.monotonic() - answered > self.silence:
                raise Refused(f"no daemon has answered for {self.silence} seconds")
            elif again and self.daemon.pid() is None and (started is None or started.poll() is not None):
                started = self.daemon.start(self.live(), arguments)
            time.sleep(0.5)
        raise Refused(f"the daemon had not moved onto the installed build after {self.wait} seconds")

    def _starts(self, started):
        loading = started is not None and started.poll() is None and self.daemon.holder() is None
        return loading or self.daemon.starting()

    def _put_back(self, before):
        if not (before / "here/x100d").is_file():
            raise Refused("there was no earlier build to put back")
        with self._folder("now-") as now:
            copy_databases(self.daemon.data, now)
            problem = self._problem_on_a_copy(before / "here", now)
        if problem:
            raise Refused(f"the earlier build {problem}\nIt was not put back. It is in {before}, with the data of then.")
        stuck = self.daemon.stuck(self.live())
        with self._window_closed():
            write(self.unfinished, str(before))
            self._put(before)
            if stuck:
                self._stop(stuck)
            self._until_it_runs(before, again=True)
        self.replaced.unlink(missing_ok=True)
        self.unfinished.unlink()
        say(f"RESTORED the build saved in {before}")

    def _stop(self, pid):
        for how in [signal.SIGTERM, signal.SIGKILL]:
            until = time.monotonic() + self.silence
            while self.daemon.holder() == pid and time.monotonic() < until:
                with contextlib.suppress(ProcessLookupError):
                    os.kill(pid, how)
                time.sleep(1)

    def _forget_old_versions(self):
        for old in sorted(self.versions.glob("*-before-*"))[:-VERSIONS_KEPT]:
            shutil.rmtree(old)


def options():
    parser = argparse.ArgumentParser(description=WHAT, formatter_class=argparse.RawDescriptionHelpFormatter)
    path = lambda p: pathlib.Path(p).expanduser().absolute()
    parser.add_argument("action", nargs="?", choices=["install", "restore"], default="install")
    parser.add_argument("--commit", default=os.environ.get("X100_COMMIT") or "HEAD")
    parser.add_argument("--built", type=path, help="install the programs in this folder and build nothing")
    parser.add_argument("--host-tests", action="store_true", help="first run the tests a sandbox cannot run")
    parser.add_argument("--no-windows", dest="windows", action="store_false")
    parser.add_argument("--programs", type=path, default=HOME / ".cargo/bin", help="where the programs go")
    parser.add_argument("--data", type=path, default=os.environ.get("X100_DATA_DIR") or SHARE / "x100")
    parser.add_argument("--state", type=path, default=SHARE / "x100-install", help="where earlier builds are kept")
    parser.add_argument("--wait", type=int, default=2700, help="seconds to wait for running turns to end")
    parser.add_argument("--silence", type=int, default=90, help="seconds without a daemon before the build goes back, times five while one starts")
    return parser.parse_args()


def main():
    chosen = options()
    if sys.platform != "linux":
        raise Refused("this installs on Linux and WSL only")
    chosen.state.mkdir(parents=True, exist_ok=True, mode=0o700)
    with open(chosen.state / "lock", "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            raise Refused("another install is running") from None
        installer = Installer(chosen)
        if chosen.action == "restore":
            return installer.restore()
        here = pathlib.Path(__file__).resolve().parent.parent
        commit = chosen.commit if chosen.built else output("git", "rev-parse", f"{chosen.commit}^{{commit}}", cwd=here)
        installer.install(commit, chosen.built)


if __name__ == "__main__":
    try:
        main()
    except (Refused, subprocess.SubprocessError) as failure:
        sys.exit(f"install: {failure}")
