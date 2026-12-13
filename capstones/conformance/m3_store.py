"""Milestone 3: Postgres. Concurrent claims, concurrent idempotency, restarts, query timeouts.

The concurrency tests run against the server at JOBQ_URL. The SKIP LOCKED, restart and
timeout tests start servers of their own, so they also need JOBQ_SERVER_CMD and DATABASE_URL
(the database the server at JOBQ_URL uses is fine: every test has queues of its own).
"""

import signal
import threading
import time
import unittest

from harness import (Client, JobqCase, PgProxy, background, start_server, unique)
from harness import setUpModule  # noqa: F401 (unittest calls it: is a server running?)

# Fixed text that a 5xx message must not contain: what a leaked driver or network error says.
LEAK_WORDS = ("dial", "refused", "timeout:", "deadline", "pgx", "sqlx", "postgres", "tcp", "i/o", "EOF", "127.0.0.1")


class ConcurrentClaimTest(JobqCase):
    CLAIMERS, LIMIT, ROUNDS = 12, 5, 5

    def test_concurrent_claims_never_share_and_never_wait(self):
        queue = unique()
        total = self.CLAIMERS * self.LIMIT * self.ROUNDS
        for _ in range(total):
            self.new_job(queue)
        seen = {}
        for rnd in range(self.ROUNDS):
            barrier = threading.Barrier(self.CLAIMERS)
            results = [None] * self.CLAIMERS

            def claimer(i):
                client = Client()
                barrier.wait()
                results[i] = client.claim(queue, f"w{i}", self.LIMIT, 60)

            threads = [threading.Thread(target=claimer, args=(i,)) for i in range(self.CLAIMERS)]
            for t in threads:
                t.start()
            for t in threads:
                t.join(30)
            for i, resp in enumerate(results):
                jobs = self.ok(resp, 200, f"round {rnd}, claimer {i}")["jobs"]
                self.assertEqual(
                    len(jobs), self.LIMIT,
                    f"round {rnd}: {self.CLAIMERS} simultaneous claims of {self.LIMIT} on a queue with at least "
                    f"{self.CLAIMERS * self.LIMIT} ready jobs must each return {self.LIMIT}; one returned {len(jobs)}. "
                    "A claim must skip rows another claim has locked (FOR UPDATE SKIP LOCKED), not wait for them")
                for job in jobs:
                    if job["id"] in seen:
                        self.fail(f"round {rnd}: job {job['id']} was handed to {seen[job['id']]} and to w{i}: "
                                  "two claims must never return the same job")
                    seen[job["id"]] = f"w{i}"
                    self.assertJob(job, state="running", attempt=1, worker=f"w{i}")
        self.assertEqual(len(seen), total)
        self.assertEqual(self.ok(self.client.stats(queue))["running"], total)

    def test_claims_racing_to_drain_a_queue(self):
        queue = unique()
        total = 150
        for _ in range(total):
            self.new_job(queue)
        claimed, lock, errors = [], threading.Lock(), []

        def drain(i):
            client = Client()
            while True:
                resp = client.claim(queue, f"d{i}", 7, 60)
                if resp.status != 200:
                    errors.append(resp)
                    return
                jobs = resp.json()["jobs"]
                if not jobs:
                    return
                with lock:
                    claimed.extend(j["id"] for j in jobs)

        threads = [threading.Thread(target=drain, args=(i,)) for i in range(10)]
        for t in threads:
            t.start()
        for t in threads:
            t.join(60)
        self.assertEqual(errors, [], "every claim succeeds")
        self.assertEqual(len(claimed), len(set(claimed)), "no job is handed out twice")
        self.assertEqual(len(claimed), total, "every job is handed out")


class SkipLockedTest(JobqCase):
    def test_a_slow_claim_does_not_hold_up_another(self):
        # Two servers on one database. The slow one's replies from Postgres are each 0.5 s late,
        # so its claim transaction holds its row locks for a second or more. Claims on the fast
        # one, made all along, must skip those rows rather than wait for them. (A claim made of
        # a single statement holds its locks for no time at all, and passes too.)
        delay = 0.5
        proxy = PgProxy(self)
        _, slow = start_server(self, database_url=proxy.database_url, JOBQ_DB_TIMEOUT_MS=30000)
        _, fast = start_server(self)
        queue = unique()
        for _ in range(200):
            self.ok(fast.enqueue(queue), 201)
        proxy.reply_delay = delay
        done = threading.Event()
        slow_result = {}

        def slow_claim():
            slow_result["resp"] = slow.claim(queue, "slow", 5, 60)
            done.set()

        threading.Thread(target=slow_claim, daemon=True).start()
        latencies = []
        while not done.is_set():
            start = time.monotonic()
            jobs = self.ok(fast.claim(queue, "fast", 1, 60), 200, "a claim on the fast server")["jobs"]
            latencies.append(time.monotonic() - start)
            self.assertEqual(len(jobs), 1, "the queue ran dry: the test needs more jobs")
            time.sleep(0.03)
        self.assertEqual(len(self.ok(slow_result["resp"], 200, "the slow claim")["jobs"]), 5)
        self.assertGreater(len(latencies), 5, "the fast server claimed while the slow claim ran")
        worst = max(latencies)
        self.assertLess(worst, delay * 0.7,
                        f"a claim took {worst:.2f}s while another server's claim held rows: claims must skip "
                        "rows another claim has locked (FOR UPDATE SKIP LOCKED), not wait for them")


class ConcurrentIdempotencyTest(JobqCase):
    N = 16

    def race(self, queue, bodies, key):
        barrier = threading.Barrier(len(bodies))
        results = [None] * len(bodies)

        def send(i):
            client = Client()
            barrier.wait()
            results[i] = client.post(f"/v1/queues/{queue}/jobs", raw=bodies[i], headers={"Idempotency-Key": key})

        threads = [threading.Thread(target=send, args=(i,)) for i in range(len(bodies))]
        for t in threads:
            t.start()
        for t in threads:
            t.join(30)
        return results

    def test_one_key_one_body(self):
        queue, key = unique(), unique("key")
        results = self.race(queue, [b'{"payload": {"n": 1}}'] * self.N, key)
        statuses = sorted(r.status for r in results)
        self.assertEqual(statuses, [200] * (self.N - 1) + [201],
                         f"of {self.N} simultaneous enqueues with one key and one body, exactly one is 201 "
                         f"and the rest 200; got {statuses}")
        self.assertEqual(len({r.json()["id"] for r in results}), 1, "they all return the same job")
        self.assertEqual(self.ok(self.client.stats(queue))["queued"], 1)

    def test_one_key_different_bodies(self):
        queue, key = unique(), unique("key")
        results = self.race(queue, [b'{"payload": {"n": %d}}' % i for i in range(self.N)], key)
        statuses = sorted(r.status for r in results)
        self.assertEqual(statuses, [201] + [409] * (self.N - 1),
                         f"of {self.N} simultaneous enqueues with one key and different bodies, one is 201 and "
                         f"the rest 409; got {statuses}")
        for r in results:
            if r.status == 409:
                self.assertError(r, 409, "idempotency_conflict")


class RestartTest(JobqCase):
    def test_jobs_and_keys_survive_a_restart(self):
        server, client = start_server(self)
        queue, key = unique(), unique("key")
        raw = b'{"payload": {"keep": "me"}, "priority": 9}'
        keyed = client.post(f"/v1/queues/{queue}/jobs", raw=raw, headers={"Idempotency-Key": key})
        self.assertStatus(keyed, 201)
        untouched = self.ok(client.enqueue(queue, {"n": 0}, priority=-1), 201)
        for _ in range(3):
            self.ok(client.enqueue(queue, {"n": 1}), 201)
        held = self.ok(client.claim(queue, "w1", 1, 600))["jobs"][0]  # the keyed job: highest priority
        jobs = self.ok(client.claim(queue, "w1", 2, 600))["jobs"]
        self.ok(client.complete(jobs[0]["id"], "w1", result={"r": [1]}))
        self.ok(client.fail(jobs[1]["id"], "w1", "gone", retry=False))
        retried = self.ok(client.claim(queue, "w9", 1, 1))["jobs"][0]
        self.ok(client.fail(retried["id"], "w9", "again"))
        ids = [held["id"], jobs[0]["id"], jobs[1]["id"], retried["id"], untouched["id"]]
        before = {i: self.ok(client.job(i)) for i in ids}
        stats_before = self.ok(client.stats(queue))

        # Killed, not asked to stop: what a 201 or 200 promised must be in the database
        # already, with no chance to flush anything. (Graceful shutdown is milestone 4's.)
        server.signal(signal.SIGKILL)
        self.assertIsNotNone(server.wait(10), "the server did not die of SIGKILL")

        _, client = start_server(self)
        after = {i: self.ok(client.job(i)) for i in ids}
        self.assertEqual(after, before, "every job reads the same after a restart")
        self.assertEqual(self.ok(client.stats(queue)), stats_before)
        replay = client.post(f"/v1/queues/{queue}/jobs", raw=raw, headers={"Idempotency-Key": key})
        self.assertStatus(replay, 200, "an idempotency key is remembered across a restart")
        self.assertEqual(replay.json()["id"], keyed.json()["id"])
        self.ok(client.heartbeat(held["id"], "w1", 600), 200, "a lease survives a restart")
        time.sleep(0.1)  # past the retried job's backoff
        ready = {j["id"] for j in self.ok(client.claim(queue, "w2", 10))["jobs"]}
        self.assertEqual(ready, {retried["id"], untouched["id"]}, "after a restart the queued jobs, and only they, are ready")


class DatabaseTimeoutTest(JobqCase):
    def test_a_hung_database_is_503_within_the_timeout(self):
        proxy = PgProxy(self)
        _, client = start_server(self, database_url=proxy.database_url, JOBQ_DB_TIMEOUT_MS=500)
        job = self.ok(client.enqueue(unique()), 201)
        proxy.pause_when_quiet()
        for name, call in (("GET a job", lambda: client.job(job["id"])),
                           ("enqueue", lambda: client.enqueue(unique())),
                           ("claim", lambda: client.claim(unique(), "w"))):
            with self.subTest(name):
                start = time.monotonic()
                resp = call()
                took = time.monotonic() - start
                err = self.assertError(resp, 503, "unavailable",
                                       f"{name} while the database hangs, with JOBQ_DB_TIMEOUT_MS=500")
                self.assertLess(took, 3, f"{name}: a hung database must time out after JOBQ_DB_TIMEOUT_MS "
                                         f"(500 ms), not hang; it took {took:.1f}s")
                for word in LEAK_WORDS:
                    self.assertNotIn(word.lower(), err["message"].lower(),
                                     f"a 503's message must be fixed text, not the internal error: {err['message']!r}")
        self.assertError(client.get("/readyz"), 503, "unavailable", "/readyz while the database hangs")
        proxy.resume()
        self.wait_until(lambda: client.get("/readyz").status == 200, 15,
                        "/readyz never recovered after the database came back")
        self.wait_until(lambda: client.job(job["id"]).status == 200, 15,
                        "GET never recovered after the database came back")

    def test_a_slow_query_within_the_timeout_succeeds(self):
        proxy = PgProxy(self)
        _, client = start_server(self, database_url=proxy.database_url, JOBQ_DB_TIMEOUT_MS=5000)
        job = self.ok(client.enqueue(unique()), 201)
        proxy.pause_when_quiet()
        pending = background(lambda: client.job(job["id"]))
        self.wait_until(proxy.held_bytes, 5, "the GET never reached the database")
        time.sleep(0.3)
        proxy.resume()
        self.assertEqual(self.ok(pending(10))["id"], job["id"])


if __name__ == "__main__":
    unittest.main()
