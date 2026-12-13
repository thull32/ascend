"""Shared helpers for the jobq conformance suite (Python 3.11+, standard library only).

The suite is black-box: it speaks HTTP to a server at JOBQ_URL, and starts and
signals processes given as commands (JOBQ_SERVER_CMD, JOBQ_WORKER_CMD). It knows
nothing about the language they are written in. See README.md.
"""

import atexit
import datetime as dt
import http.client
import json
import os
import random
import re
import shlex
import socket
import string
import subprocess
import sys
import threading
import time
import unittest
import urllib.parse

JOBQ_URL = os.environ.get("JOBQ_URL", "http://127.0.0.1:18200").rstrip("/")
# The backoff base the server at JOBQ_URL was started with, in milliseconds.
BACKOFF_SCALE_MS = int(os.environ.get("JOBQ_BACKOFF_SCALE_MS", "20"))
PORT_RANGE = os.environ.get("JOBQ_TEST_PORTS", "18250-18299")

TIME_RE = re.compile(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d{1,9})?Z$")
UUID_RE = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
REQUEST_ID_RE = re.compile(r"^[A-Za-z0-9._-]{1,128}$")
JOB_KEYS = {
    "id", "queue", "state", "payload", "result", "last_error", "attempt", "max_attempts",
    "priority", "run_at", "lease_expires_at", "worker", "created_at", "updated_at",
}
STATES = ("queued", "running", "succeeded", "dead", "cancelled")


def parse_time(s):
    """Parses a jobq time (RFC 3339, UTC, Z) into an aware datetime, to the microsecond."""
    if not isinstance(s, str) or not TIME_RE.match(s):
        raise AssertionError(f"{s!r} is not an RFC 3339 UTC time like 2026-03-01T12:00:00.123456Z")
    whole, _, frac = s[:-1].partition(".")
    t = dt.datetime.strptime(whole, "%Y-%m-%dT%H:%M:%S").replace(tzinfo=dt.timezone.utc)
    return t + dt.timedelta(microseconds=int((frac + "000000")[:6]))


def ms(delta):
    """A timedelta in milliseconds, as a float."""
    return delta / dt.timedelta(milliseconds=1)


def rfc3339(t):
    return t.astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


def unique(prefix="t"):
    """A name no other test uses: queues, workers and keys are never shared."""
    return prefix + "-" + "".join(random.choices(string.ascii_lowercase + string.digits, k=12))


# HTTP ----------------------------------------------------------------------


class Response:
    def __init__(self, method, path, status, headers, body):
        self.method, self.path, self.status, self.headers, self.body = method, path, status, headers, body

    def json(self):
        try:
            return json.loads(self.body)
        except ValueError:
            raise AssertionError(f"{self.method} {self.path} answered {self.status} with a body that is not JSON: {self.body[:300]!r}")

    def __repr__(self):
        return f"{self.method} {self.path} -> {self.status} {self.body[:500].decode('utf-8', 'replace')}"


class Client:
    def __init__(self, base_url=JOBQ_URL):
        u = urllib.parse.urlsplit(base_url)
        if u.scheme != "http" or not u.hostname:
            raise ValueError(f"JOBQ_URL must look like http://127.0.0.1:18200, not {base_url!r}")
        self.host, self.port = u.hostname, u.port or 80

    def request(self, method, path, body=None, *, raw=None, headers=None,
                content_type="application/json", timeout=15):
        """Sends one request on a fresh connection. body is JSON-encoded; raw is sent as is."""
        hdrs = dict(headers or {})
        data = raw if raw is not None else (None if body is None else json.dumps(body).encode())
        if data is not None and content_type is not None:
            hdrs.setdefault("Content-Type", content_type)
        conn = http.client.HTTPConnection(self.host, self.port, timeout=timeout)
        try:
            conn.request(method, path, body=data, headers=hdrs)
            r = conn.getresponse()
            return Response(method, path, r.status, r.headers, r.read())
        finally:
            conn.close()

    def get(self, path, **kw):
        return self.request("GET", path, **kw)

    def post(self, path, body=None, **kw):
        return self.request("POST", path, body, **kw)

    # The API, one method per endpoint.
    def enqueue(self, queue, payload=None, key=None, **fields):
        body = {"payload": {} if payload is None else payload, **fields}
        return self.post(f"/v1/queues/{queue}/jobs", body, headers={"Idempotency-Key": key} if key else None)

    def job(self, job_id):
        return self.get(f"/v1/jobs/{job_id}")

    def cancel(self, job_id):
        return self.request("DELETE", f"/v1/jobs/{job_id}")

    def claim(self, queue, worker, limit=1, lease_seconds=30):
        return self.post(f"/v1/queues/{queue}/claim", {"worker": worker, "limit": limit, "lease_seconds": lease_seconds})

    def heartbeat(self, job_id, worker, lease_seconds=30):
        return self.post(f"/v1/jobs/{job_id}/heartbeat", {"worker": worker, "lease_seconds": lease_seconds})

    def complete(self, job_id, worker, **fields):
        return self.post(f"/v1/jobs/{job_id}/complete", {"worker": worker, **fields})

    def fail(self, job_id, worker, error="boom", **fields):
        return self.post(f"/v1/jobs/{job_id}/fail", {"worker": worker, "error": error, **fields})

    def stats(self, queue):
        return self.get(f"/v1/queues/{queue}/stats")


# Test case base ------------------------------------------------------------


class JobqCase(unittest.TestCase):
    """A test against the server at JOBQ_URL, with helpers that fail in the spec's terms."""

    maxDiff = 4000

    @classmethod
    def setUpClass(cls):
        cls.client = Client()

    # Requests that must succeed.

    def ok(self, resp, status=200, what=""):
        self.assertStatus(resp, status, what)
        return resp.json()

    def new_job(self, queue, payload=None, **fields):
        job = self.ok(self.client.enqueue(queue, payload, **fields), 201, "enqueue")
        self.assertJob(job)
        return job

    def claim_one(self, queue, worker="w1", lease_seconds=30):
        jobs = self.ok(self.client.claim(queue, worker, 1, lease_seconds), 200, "claim")["jobs"]
        self.assertEqual(len(jobs), 1, f"claim on {queue} returned {len(jobs)} jobs, want 1 ready job")
        return jobs[0]

    # Assertions.

    def assertStatus(self, resp, status, what=""):
        if resp.status != status:
            self.fail(f"{what + ': ' if what else ''}{resp.method} {resp.path} answered {resp.status}, "
                      f"want {status}. Body: {resp.body[:500].decode('utf-8', 'replace')}")

    def assertError(self, resp, status, code, what=""):
        """The response is the spec's error format with this status and code."""
        self.assertStatus(resp, status, what)
        ctype = resp.headers.get("Content-Type", "")
        self.assertTrue(ctype.startswith("application/json"),
                        f"{resp.method} {resp.path}: an error must have Content-Type application/json, got {ctype!r}")
        body = resp.json()
        err = body.get("error") if isinstance(body, dict) else None
        if not (isinstance(err, dict) and set(err) >= {"code", "message"}):
            self.fail(f"{resp.method} {resp.path}: want an error body "
                      f'{{"error": {{"code": ..., "message": ...}}}}, got {body!r}')
        self.assertEqual(err["code"], code, f"{what + ': ' if what else ''}{resp.method} {resp.path}: error code")
        self.assertTrue(isinstance(err["message"], str) and err["message"],
                        f"{resp.method} {resp.path}: error message must be a non-empty string, got {err['message']!r}")
        return err

    def assertJob(self, job, **want):
        """job has the spec's 14 members with the right types and invariants, and the given values."""
        self.assertIsInstance(job, dict, "a job is a JSON object")
        self.assertEqual(set(job), JOB_KEYS, "a job has exactly the spec's 14 members")
        self.assertRegex(job["id"], UUID_RE, "id is a lowercase hyphenated UUID")
        self.assertIn(job["state"], STATES)
        self.assertIsInstance(job["payload"], dict, "payload is a JSON object")
        for k in ("run_at", "created_at", "updated_at"):
            parse_time(job[k])
        running = job["state"] == "running"
        for k in ("worker", "lease_expires_at"):
            self.assertEqual(job[k] is not None, running,
                             f"{k} must be non-null exactly when the job is running; job: {job}")
        if job["lease_expires_at"] is not None:
            parse_time(job["lease_expires_at"])
        if job["state"] != "succeeded":
            self.assertIsNone(job["result"], f"only a succeeded job has a result; job: {job}")
        for k, v in want.items():
            self.assertEqual(job[k], v, f"job member {k}; job: {job}")

    def assertLease(self, job, lease_seconds):
        """lease_expires_at == updated_at + lease_seconds, exactly."""
        got = parse_time(job["lease_expires_at"]) - parse_time(job["updated_at"])
        self.assertEqual(got, dt.timedelta(seconds=lease_seconds),
                         f"lease_expires_at - updated_at should be lease_seconds={lease_seconds} exactly; job: {job}")

    def wait_until(self, predicate, timeout, message, interval=0.02):
        """Polls predicate until it returns something truthy, which it returns."""
        deadline = time.monotonic() + timeout
        while True:
            value = predicate()
            if value:
                return value
            if time.monotonic() > deadline:
                self.fail(f"after {timeout}s: {message}")
            time.sleep(interval)

    def wait_for_state(self, job_id, states, timeout=10):
        if isinstance(states, str):
            states = (states,)
        last = {}

        def reached():
            last["job"] = self.ok(self.client.job(job_id))
            return last["job"] if last["job"]["state"] in states else None

        return self.wait_until(reached, timeout,
                               f"job {job_id} never reached {'/'.join(states)}; last seen: {last.get('job')}")

    def need(self, *names):
        """Skips a test that needs configuration the user has not given (fails it under JOBQ_REQUIRE_ALL=1).

        The skips are summed up, by variable, when the run ends.
        """
        missing = [n for n in names if not os.environ.get(n)]
        if not missing:
            return
        if os.environ.get("JOBQ_REQUIRE_ALL"):
            self.fail(f"this test needs {', '.join(missing)}, and JOBQ_REQUIRE_ALL is set (see README.md)")
        for name in missing:
            _skipped_for.setdefault(name, set()).add(self.id())
        self.skipTest(f"needs {', '.join(missing)}")


# Checks that run once per run of the suite --------------------------------

# What each variable a test may need is for, for the summary of skipped tests.
NEEDS = {
    "JOBQ_SERVER_CMD": "the command that starts your server, a built binary",
    "JOBQ_WORKER_CMD": "the command that starts your worker, a built binary",
    "DATABASE_URL": "the Postgres URL for the servers the suite starts itself",
}
_skipped_for = {}  # variable -> ids of the tests skipped for want of it
_server_problem = None  # why JOBQ_URL is unusable; None until checked, "" if fine
_server_reported = False


def setUpModule():
    """Every suite file imports this as its own setUpModule.

    It checks, once per run, that a server answers at JOBQ_URL. If none does,
    the first suite file to run reports one error that says so, and the others
    are skipped with a pointer to it: a run against no server must not pass,
    and must not wait on a dead address once per test class.
    """
    global _server_problem, _server_reported
    if _server_problem is None:
        try:
            Client().get("/healthz", timeout=2)
            _server_problem = ""
        except OSError as e:
            _server_problem = (
                f"no jobq server answers at JOBQ_URL={JOBQ_URL} ({type(e).__name__}: {e}).\n"
                "The suite tests a running server: start yours first, with JOBQ_BACKOFF_SCALE_MS=20 "
                "(in your project, `make run` in another terminal), or set JOBQ_URL to where it listens. "
                "If it was started and is not listening, it may have exited at start-up: look at its output.")
    if not _server_problem:
        return
    if not _server_reported:
        _server_reported = True
        raise AssertionError(_server_problem)
    raise unittest.SkipTest(f"not run: no server at {JOBQ_URL} (see the error above)")


def _summarise_skips():
    if not _skipped_for:
        return
    lines = ["", "jobq conformance: tests were SKIPPED because these variables are not set:"]
    for name, ids in sorted(_skipped_for.items()):
        tests = "1 test" if len(ids) == 1 else f"{len(ids)} tests"
        lines.append(f"  {name}, {NEEDS.get(name, 'see README.md')}: needed by {tests}, e.g. {sorted(ids)[0]}")
    lines.append("Set them to run those tests (see README.md); JOBQ_REQUIRE_ALL=1 makes a missing one fail.")
    print("\n".join(lines), file=sys.stderr)


atexit.register(_summarise_skips)


# Processes -----------------------------------------------------------------


def free_port():
    lo, hi = (int(p) for p in PORT_RANGE.split("-"))
    ports = list(range(lo, hi + 1))
    random.shuffle(ports)
    for port in ports:
        with socket.socket() as s:
            try:
                s.bind(("127.0.0.1", port))
                return port
            except OSError:
                continue
    raise RuntimeError(f"no free port in JOBQ_TEST_PORTS={PORT_RANGE}")


def child_env(**overrides):
    """The suite's environment without jobq's variables, plus overrides: a child sees only what a test sets."""
    env = {k: v for k, v in os.environ.items() if not (k.startswith("JOBQ_") or k == "DATABASE_URL")}
    env.update({k: str(v) for k, v in overrides.items() if v is not None})
    return env


class Process:
    """A started command whose output is collected line by line."""

    def __init__(self, var, env):
        cmd = os.environ.get(var)
        if not cmd:
            raise AssertionError(f"set {var} to the command that starts the program (see README.md)")
        self.name = var
        self.proc = subprocess.Popen(shlex.split(cmd), env=env, stdin=subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.stdout, self.stderr = [], []
        self._readers = [threading.Thread(target=self._read, args=(f, out), daemon=True)
                         for f, out in ((self.proc.stdout, self.stdout), (self.proc.stderr, self.stderr))]
        for r in self._readers:
            r.start()

    @staticmethod
    def _read(f, out):
        for line in iter(f.readline, b""):
            out.append(line.decode("utf-8", "replace").rstrip("\n"))
        f.close()

    def alive(self):
        return self.proc.poll() is None

    def signal(self, sig):
        self.proc.send_signal(sig)

    def wait(self, timeout):
        """Waits for exit; returns the exit status, or None if still running after timeout."""
        try:
            code = self.proc.wait(timeout)
        except subprocess.TimeoutExpired:
            return None
        for r in self._readers:
            r.join(2)
        return code

    def stop(self):
        """Ends the process however it takes: used in cleanups."""
        if self.alive():
            self.proc.terminate()
            if self.wait(5) is None:
                self.proc.kill()
                self.wait(5)

    def output(self, limit=40):
        lines = [f"stdout: {l}" for l in self.stdout[-limit:]] + [f"stderr: {l}" for l in self.stderr[-limit:]]
        return "\n".join(lines) or "(no output)"

    def log_records(self):
        """Every stdout line, parsed as a JSON object (the spec's log format)."""
        records = []
        for line in list(self.stdout):
            try:
                rec = json.loads(line)
            except ValueError:
                raise AssertionError(f"{self.name}: stdout line is not JSON: {line!r}")
            if not isinstance(rec, dict):
                raise AssertionError(f"{self.name}: log line is not a JSON object: {line!r}")
            records.append(rec)
        return records


def start_server(case, database_url=None, wait=True, **env):
    """Starts JOBQ_SERVER_CMD on a free port and waits until /healthz answers.

    Returns (process, client). The process is stopped when the test ends.
    """
    case.need("JOBQ_SERVER_CMD", "DATABASE_URL")
    port = free_port()
    env.setdefault("JOBQ_BACKOFF_SCALE_MS", BACKOFF_SCALE_MS)
    proc = Process("JOBQ_SERVER_CMD", child_env(
        DATABASE_URL=database_url or os.environ["DATABASE_URL"], JOBQ_ADDR=f"127.0.0.1:{port}", **env))
    case.addCleanup(proc.stop)
    client = Client(f"http://127.0.0.1:{port}")
    if wait:
        deadline = time.monotonic() + 30
        while True:
            if not proc.alive():
                case.fail(f"the server exited with status {proc.proc.returncode} at start-up:\n{proc.output()}")
            try:
                if client.get("/healthz", timeout=2).status == 200:
                    break
            except OSError:
                pass
            if time.monotonic() > deadline:
                case.fail(f"the server did not answer /healthz within 30s:\n{proc.output()}")
            time.sleep(0.05)
    return proc, client


def start_worker(case, queue, url=JOBQ_URL, **env):
    """Starts JOBQ_WORKER_CMD on queue. The process is stopped when the test ends."""
    case.need("JOBQ_WORKER_CMD")
    env.setdefault("JOBQ_WORKER_ID", unique("worker"))
    proc = Process("JOBQ_WORKER_CMD", child_env(JOBQ_URL=url, JOBQ_QUEUE=queue, **env))
    case.addCleanup(proc.stop)
    return proc


def run_to_exit(case, var, timeout=10, **env):
    """Runs a command that should exit (a bad configuration); returns (status, output).

    A process that does not exit is stopped before the test fails, so that it
    holds no port for the next subtest.
    """
    case.need(var)
    proc = Process(var, child_env(**env))
    case.addCleanup(proc.stop)
    code = proc.wait(timeout)
    if code is None:
        proc.stop()
        case.fail(f"{var} was still running after {timeout}s; it should have refused its configuration "
                  f"{env}:\n{proc.output()}")
    return code, "\n".join(proc.stdout + proc.stderr)


# A TCP proxy in front of Postgres -----------------------------------------


class PgProxy:
    """Forwards TCP connections to Postgres, and can pause or cut them.

    The server under test is pointed at the proxy (proxy.database_url), so a test
    can make its database slow (pause: bytes are held, not lost) or unreachable
    (down: connections are closed and new ones refused) without touching
    Postgres itself.
    """

    def __init__(self, case, database_url=None):
        case.need("DATABASE_URL", "JOBQ_SERVER_CMD")  # a proxy fronts a server the test starts
        url = urllib.parse.urlsplit(database_url or os.environ["DATABASE_URL"])
        if url.scheme not in ("postgres", "postgresql") or not url.hostname:
            case.fail("DATABASE_URL must be a URL, postgres://user:password@host:port/db")
        self.target = (url.hostname, url.port or 5432)
        self.port = free_port()
        netloc = url.netloc.rsplit("@", 1)
        userinfo = netloc[0] + "@" if len(netloc) == 2 else ""
        self.database_url = urllib.parse.urlunsplit(url._replace(netloc=f"{userinfo}127.0.0.1:{self.port}"))
        self._lock = threading.Lock()
        self._flowing = threading.Event()
        self._flowing.set()
        self._socks = set()
        self._held_bytes = 0
        self._last_traffic = time.monotonic()
        # Seconds by which every reply from Postgres is late: each round trip
        # of the server's, and so each of its transactions, takes that much
        # longer, while Postgres itself runs at full speed.
        self.reply_delay = 0.0
        self._stopped = False
        self._listener = None
        self._listen()
        case.addCleanup(self.close)

    def _listen(self):
        ln = socket.socket()
        ln.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        ln.bind(("127.0.0.1", self.port))
        ln.listen(64)
        with self._lock:
            self._listener = ln
        threading.Thread(target=self._accept, args=(ln,), daemon=True).start()

    def _accept(self, ln):
        while True:
            try:
                client, _ = ln.accept()
            except OSError:
                return  # closed
            try:
                upstream = socket.create_connection(self.target, timeout=5)
                upstream.settimeout(None)
            except OSError:
                client.close()
                continue
            with self._lock:
                # down() may have run while this connection was being set up:
                # it must not get through.
                if self._stopped or self._listener is not ln:
                    client.close()
                    upstream.close()
                    return
                self._socks.update((client, upstream))
                self._last_traffic = time.monotonic()
            for src, dst, replies in ((client, upstream, False), (upstream, client, True)):
                threading.Thread(target=self._pump, args=(src, dst, replies), daemon=True).start()

    def _pump(self, src, dst, replies):
        try:
            while True:
                data = src.recv(65536)
                if not data:
                    break
                if replies and self.reply_delay:
                    time.sleep(self.reply_delay)
                if not self._flowing.is_set():
                    with self._lock:
                        self._held_bytes += len(data)
                    self._flowing.wait()
                with self._lock:
                    if self._stopped or dst not in self._socks:
                        break
                dst.sendall(data)
                with self._lock:
                    self._last_traffic = time.monotonic()
        except OSError:
            pass
        finally:
            for s in (src, dst):
                self._drop(s)

    def _drop(self, s):
        with self._lock:
            self._socks.discard(s)
        try:
            s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        s.close()

    def held_bytes(self):
        """Bytes received while paused: nonzero once a query is stuck behind the pause."""
        with self._lock:
            return self._held_bytes

    def pause_when_quiet(self, period=0.25, timeout=5):
        """Waits until nothing has crossed the proxy for `period` seconds, then pauses.

        A server's driver may still be talking to the database after a response (a
        pool can ping a connection it takes back): bytes held after this pause
        belong to requests made after it.
        """
        deadline = time.monotonic() + timeout
        while True:
            with self._lock:
                idle = time.monotonic() - self._last_traffic
            if idle >= period:
                break
            if time.monotonic() > deadline:
                raise AssertionError(f"the server's database traffic never paused for {period}s")
            time.sleep(period / 5)
        self.pause()

    def pause(self):
        """Hold every byte from now on, in both directions: the database seems to hang."""
        with self._lock:
            self._held_bytes = 0
        self._flowing.clear()

    def resume(self):
        """Deliver what was held and carry on."""
        self._flowing.set()

    def down(self):
        """Close every connection and refuse new ones: the database seems to be gone.

        When down() returns, no connection, open or new, reaches the database.
        """
        with self._lock:
            ln, self._listener = self._listener, None
            socks = list(self._socks)
        if ln is not None:
            try:
                # On Linux, close() alone does not wake a thread blocked in
                # accept(), which would accept one more connection.
                ln.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            ln.close()
        for s in socks:
            self._drop(s)
        self._flowing.set()

    def up(self):
        """Accept connections again after down()."""
        self._listen()

    def close(self):
        with self._lock:
            self._stopped = True
        self._flowing.set()
        self.down()


def connection_refused(port):
    """Whether a TCP connection to 127.0.0.1:port is refused (nothing listens)."""
    with socket.socket() as s:
        s.settimeout(2)
        try:
            s.connect(("127.0.0.1", port))
        except ConnectionRefusedError:
            return True
        except OSError:
            return False
        return False


def find_key(obj, key):
    """Every value of key at any depth of a parsed JSON value."""
    if isinstance(obj, dict):
        for k, v in obj.items():
            if k == key:
                yield v
            yield from find_key(v, key)
    elif isinstance(obj, list):
        for v in obj:
            yield from find_key(v, key)


def level_of(record):
    for v in find_key(record, "level"):
        if isinstance(v, str):
            return v.lower()
    return None


def background(fn):
    """Runs fn in a thread; returns a function that waits for its result (or exception)."""
    box = {}

    def target():
        try:
            box["value"] = fn()
        except BaseException as e:  # handed to the waiting test
            box["error"] = e

    t = threading.Thread(target=target, daemon=True)
    t.start()

    def result(timeout=30):
        t.join(timeout)
        if t.is_alive():
            raise AssertionError(f"background call did not finish within {timeout}s")
        if "error" in box:
            raise box["error"]
        return box["value"]

    return result

