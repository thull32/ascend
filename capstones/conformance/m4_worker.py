"""Milestone 4: the worker, and graceful shutdown of both programs.

Workers run against the server at JOBQ_URL (started with JOBQ_BACKOFF_SCALE_MS=20) and are
started from JOBQ_WORKER_CMD. The server shutdown tests start servers of their own from
JOBQ_SERVER_CMD with DATABASE_URL.
"""

import datetime as dt
import signal
import threading
import time
import unittest

from harness import (JobqCase, PgProxy, background, connection_refused, free_port, parse_time,
                     start_server, start_worker, unique)
from harness import setUpModule  # noqa: F401 (unittest calls it: is a server running?)


class WorkerCase(JobqCase):
    def worker(self, queue, **env):
        env.setdefault("JOBQ_POLL_MS", 50)
        return start_worker(self, queue, **env)

    def finished(self, job, timeout=15):
        return self.wait_for_state(job["id"], ("succeeded", "dead", "cancelled"), timeout)

    def assertExits(self, proc, timeout, what):
        code = proc.wait(timeout)
        if code is None:
            self.fail(f"{what}: the process was still running {timeout}s later:\n{proc.output()}")
        self.assertEqual(code, 0, f"{what}: exit status\n{proc.output()}")


class KindsTest(WorkerCase):
    def test_echo(self):
        queue = unique()
        self.worker(queue)
        job = self.new_job(queue, {"kind": "echo", "value": {"a": [1, "two", None]}})
        bare = self.new_job(queue, {"kind": "echo"})
        self.assertJob(self.finished(job), state="succeeded", result={"a": [1, "two", None]}, attempt=1)
        self.assertJob(self.finished(bare), state="succeeded", result=None)

    def test_sleep(self):
        queue = unique()
        self.worker(queue)
        job = self.finished(self.new_job(queue, {"kind": "sleep", "ms": 300}))
        self.assertJob(job, state="succeeded", attempt=1)
        result = job["result"]
        self.assertEqual(set(result), {"started_at", "finished_at"}, f"sleep's result: {result}")
        took = parse_time(result["finished_at"]) - parse_time(result["started_at"])
        self.assertGreaterEqual(took, dt.timedelta(milliseconds=300), "a sleep of 300 ms takes at least that")

    def test_fail_retries_until_dead(self):
        queue = unique()
        self.worker(queue)
        job = self.finished(self.new_job(queue, {"kind": "fail", "error": "printer on fire"}, max_attempts=3))
        self.assertJob(job, state="dead", attempt=3, last_error="printer on fire")

    def test_flaky_succeeds_on_the_nth_attempt(self):
        queue = unique()
        self.worker(queue)
        job = self.finished(self.new_job(queue, {"kind": "flaky", "succeed_on": 3}, max_attempts=5))
        self.assertJob(job, state="succeeded", attempt=3, result={"attempt": 3})
        self.assertIsNotNone(job["last_error"], "the failed attempts left a last_error")

    def test_unknown_kinds_fail_without_retry(self):
        queue = unique()
        self.worker(queue)
        job = self.finished(self.new_job(queue, {"kind": "resize-image"}, max_attempts=5))
        self.assertJob(job, state="dead", attempt=1)
        self.assertIn("resize-image", job["last_error"], "the error names the unknown kind")
        self.assertJob(self.finished(self.new_job(queue, {"no": "kind"}, max_attempts=5)), state="dead", attempt=1)

    def test_unusable_payloads_fail_without_retry(self):
        queue = unique()
        self.worker(queue)
        for payload in ({"kind": "sleep", "ms": -5}, {"kind": "sleep", "ms": "soon"}, {"kind": "sleep"},
                        {"kind": "flaky", "succeed_on": "x"}, {"kind": "fail", "error": 42}):
            with self.subTest(payload):
                job = self.finished(self.new_job(queue, payload, max_attempts=5))
                self.assertJob(job, state="dead", attempt=1)


class ConcurrencyTest(WorkerCase):
    def test_runs_up_to_concurrency_jobs_at_once(self):
        queue = unique()
        jobs = [self.new_job(queue, {"kind": "sleep", "ms": 400}) for _ in range(9)]
        peak, stop = [0], threading.Event()

        def watch():  # the server's view: never more than 3 running
            while not stop.is_set():
                peak[0] = max(peak[0], self.ok(self.client.stats(queue))["running"])
                time.sleep(0.02)

        watcher = threading.Thread(target=watch)
        watcher.start()
        try:
            self.worker(queue, JOBQ_CONCURRENCY=3)
            done = [self.finished(j, 20) for j in jobs]
        finally:
            stop.set()
            watcher.join()
        for j in done:
            self.assertJob(j, state="succeeded", attempt=1)
        intervals = [(parse_time(j["result"]["started_at"]), parse_time(j["result"]["finished_at"])) for j in done]
        events = sorted([(s, 1) for s, _ in intervals] + [(f, -1) for _, f in intervals], key=lambda e: (e[0], e[1]))
        overlap = most = 0
        for _, delta in events:
            overlap += delta
            most = max(most, overlap)
        self.assertLessEqual(most, 3, "with JOBQ_CONCURRENCY=3 the worker never runs more than 3 jobs at once")
        self.assertLessEqual(peak[0], 3, "with JOBQ_CONCURRENCY=3 the worker never holds more than 3 jobs")
        self.assertEqual(most, 3, "with 9 jobs waiting and JOBQ_CONCURRENCY=3, the worker runs 3 at once")


class HeartbeatTest(WorkerCase):
    def test_heartbeats_keep_a_long_job_leased(self):
        queue = unique()
        self.worker(queue, JOBQ_LEASE_SECONDS=1)
        job = self.new_job(queue, {"kind": "sleep", "ms": 2500})
        first = self.wait_for_state(job["id"], "running")
        time.sleep(1.5)  # past the first lease
        self.assertEqual(self.ok(self.client.claim(queue, "thief", 10, 30))["jobs"], [],
                         "a job whose worker heartbeats is not claimable, though its first 1 s lease has passed")
        now = self.ok(self.client.job(job["id"]))
        self.assertGreater(parse_time(now["lease_expires_at"]), parse_time(first["lease_expires_at"]),
                           "heartbeats move lease_expires_at forward")
        self.assertJob(self.finished(job), state="succeeded", attempt=1)

    def test_gives_up_a_job_whose_lease_it_lost(self):
        queue = unique()
        proc = self.worker(queue, JOBQ_LEASE_SECONDS=1, JOBQ_CONCURRENCY=1)
        job = self.new_job(queue, {"kind": "sleep", "ms": 30000})
        self.wait_for_state(job["id"], "running")
        proc.signal(signal.SIGSTOP)  # the worker freezes: no heartbeats
        try:
            time.sleep(1.2)
            stolen = self.claim_one(queue, "thief", 60)
        finally:
            proc.signal(signal.SIGCONT)
        resumed = time.monotonic()
        self.assertJob(stolen, id=job["id"], attempt=2)
        # The worker's next heartbeat, a third of a lease away, is refused: it must cancel the
        # 30 s sleep and free its only slot, so the next job runs at once. A worker that ignores
        # lease_lost holds the slot until the sleep ends, and the echo waits for it.
        echo = self.new_job(queue, {"kind": "echo", "value": 1})
        self.assertJob(self.finished(echo, 30), state="succeeded", result=1)
        took = time.monotonic() - resumed
        self.assertLess(took, 5, f"the worker freed its slot {took:.1f}s after its lease was lost: on a heartbeat "
                                 "answered 409 lease_lost it must cancel the job (SPEC.md, The worker)")
        self.assertJob(self.ok(self.client.job(job["id"])), state="running", worker="thief", attempt=2)
        self.assertTrue(proc.alive(), "the worker survives a lost lease")


class WorkerShutdownTest(WorkerCase):
    def test_idle_worker_exits_0_on_sigterm_and_sigint(self):
        for sig in (signal.SIGTERM, signal.SIGINT):
            with self.subTest(sig.name):
                proc = self.worker(unique())
                time.sleep(0.3)
                self.assertTrue(proc.alive(), f"the worker is still running:\n{proc.output()}")
                proc.signal(sig)
                self.assertExits(proc, 3, f"an idle worker on {sig.name}")

    def test_drains_running_jobs_and_claims_no_more(self):
        queue = unique()
        proc = self.worker(queue, JOBQ_CONCURRENCY=2)
        jobs = [self.new_job(queue, {"kind": "sleep", "ms": 1500}) for _ in range(2)]
        for j in jobs:
            self.wait_for_state(j["id"], "running")
        waiting = self.new_job(queue, {"kind": "echo"})
        proc.signal(signal.SIGTERM)
        self.assertExits(proc, 8, "a worker draining two 1.5 s jobs")
        for j in jobs:
            self.assertJob(self.ok(self.client.job(j["id"])), state="succeeded", attempt=1)
        self.assertJob(self.ok(self.client.job(waiting["id"])), state="queued", attempt=0)

    def test_shutdown_timeout_cancels_jobs_and_leaves_them_leased(self):
        queue = unique()
        proc = self.worker(queue, JOBQ_SHUTDOWN_TIMEOUT_MS=300)
        job = self.new_job(queue, {"kind": "sleep", "ms": 20000})
        self.wait_for_state(job["id"], "running")
        start = time.monotonic()
        proc.signal(signal.SIGTERM)
        self.assertExits(proc, 5, "a worker whose job outlasts JOBQ_SHUTDOWN_TIMEOUT_MS=300")
        self.assertLess(time.monotonic() - start, 3, "the shutdown timeout cuts the drain short")
        self.assertJob(self.ok(self.client.job(job["id"])), state="running", attempt=1, last_error=None,
                       result=None)

    def test_unreachable_server_is_not_fatal(self):
        proc = self.worker(unique(), url=f"http://127.0.0.1:{free_port()}")
        time.sleep(1)
        self.assertTrue(proc.alive(), f"a worker keeps polling while the server is unreachable:\n{proc.output()}")
        proc.signal(signal.SIGTERM)
        self.assertExits(proc, 3, "a worker whose server is unreachable, on SIGTERM")


class ServerShutdownTest(JobqCase):
    def test_idle_server_exits_0_on_sigterm_and_sigint(self):
        for sig in (signal.SIGTERM, signal.SIGINT):
            with self.subTest(sig.name):
                proc, _ = start_server(self)
                proc.signal(sig)
                code = proc.wait(5)
                self.assertEqual(code, 0, f"an idle server on {sig.name} exits 0 promptly:\n{proc.output()}")

    def test_finishes_in_flight_requests_and_refuses_new_connections(self):
        proxy = PgProxy(self)
        proc, client = start_server(self, database_url=proxy.database_url,
                                    JOBQ_DB_TIMEOUT_MS=15000, JOBQ_SHUTDOWN_TIMEOUT_MS=15000)
        job = self.ok(client.enqueue(unique()), 201)
        proxy.pause_when_quiet()
        pending = background(lambda: client.job(job["id"]))
        self.wait_until(proxy.held_bytes, 5, "the GET never reached the database")
        proc.signal(signal.SIGTERM)
        self.wait_until(lambda: connection_refused(client.port), 5,
                        "after SIGTERM the server must stop accepting connections")
        self.assertTrue(proc.alive(), "the server waits for the request in flight")
        proxy.resume()
        self.assertEqual(self.ok(pending(10), 200, "the request in flight at SIGTERM")["id"], job["id"])
        self.assertEqual(proc.wait(10), 0, f"the server exits 0 once drained:\n{proc.output()}")

    def test_shutdown_timeout_cuts_off_slow_requests(self):
        proxy = PgProxy(self)
        proc, client = start_server(self, database_url=proxy.database_url,
                                    JOBQ_DB_TIMEOUT_MS=15000, JOBQ_SHUTDOWN_TIMEOUT_MS=300)
        job = self.ok(client.enqueue(unique()), 201)
        proxy.pause_when_quiet()
        pending = background(lambda: client.job(job["id"]))
        self.wait_until(proxy.held_bytes, 5, "the GET never reached the database")
        start = time.monotonic()
        proc.signal(signal.SIGTERM)
        code = proc.wait(5)
        took = time.monotonic() - start
        self.assertEqual(code, 0, f"a server cut off by JOBQ_SHUTDOWN_TIMEOUT_MS exits 0:\n{proc.output()}")
        self.assertLess(took, 3.5, "JOBQ_SHUTDOWN_TIMEOUT_MS=300 bounds the drain "
                                   f"(it took {took:.1f}s, with a request stuck on the database)")
        try:
            pending(5)
        except OSError:
            pass  # the connection was closed under the request: expected


if __name__ == "__main__":
    unittest.main()
