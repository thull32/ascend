"""Milestone 5: production. Metrics, structured logs, configuration validation, errors that leak nothing.

The metrics tests run against the server at JOBQ_URL. The others start their own servers
and workers, so they need JOBQ_SERVER_CMD, JOBQ_WORKER_CMD and DATABASE_URL.
"""

import os
import re
import time
import unittest
import urllib.parse
import uuid

from harness import (JobqCase, PgProxy, find_key, free_port, level_of, run_to_exit, start_server, start_worker,
                     unique)
from harness import setUpModule  # noqa: F401 (unittest calls it: is a server running?)

SAMPLE_RE = re.compile(r"^([a-zA-Z_:][a-zA-Z0-9_:]*)(?:\{(.*)\})?\s+(\S+)(?:\s+\d+)?$")
LABEL_RE = re.compile(r'([a-zA-Z_][a-zA-Z0-9_]*)="((?:[^"\\]|\\.)*)"')
LEAK_WORDS = ("dial", "refused", "connect", "deadline", "pgx", "sqlx", "postgres", "tcp", "i/o", "eof",
              "127.0.0.1", "broken pipe", "reset by peer")


def parse_metrics(text):
    """Prometheus text format -> {(name, frozenset(labels.items())): value}."""
    samples = {}
    for line in text.splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        m = SAMPLE_RE.match(line)
        if not m:
            raise AssertionError(f"/metrics line is not in the Prometheus text format: {line!r}")
        name, labels, value = m.group(1), m.group(2) or "", m.group(3)
        samples[(name, frozenset(LABEL_RE.findall(labels)))] = float(value)
    return samples


class MetricsTest(JobqCase):
    def metrics(self):
        resp = self.client.get("/metrics")
        self.assertStatus(resp, 200, "GET /metrics")
        self.assertTrue(resp.headers.get("Content-Type", "").startswith("text/plain"),
                        f"/metrics is the Prometheus text format: Content-Type {resp.headers.get('Content-Type')!r}")
        return parse_metrics(resp.body.decode())

    def value(self, samples, name, **labels):
        return samples.get((name, frozenset(labels.items())), 0.0)

    def test_job_counters(self):
        queue = unique()
        for _ in range(3):
            self.new_job(queue)
        key = unique("key")
        self.assertStatus(self.client.enqueue(queue, {"k": 1}, key=key), 201)
        self.assertStatus(self.client.enqueue(queue, {"k": 1}, key=key), 200)
        jobs = self.ok(self.client.claim(queue, "w", 3))["jobs"]
        self.ok(self.client.complete(jobs[0]["id"], "w"))
        self.ok(self.client.fail(jobs[1]["id"], "w", retry=False))
        self.ok(self.client.fail(jobs[2]["id"], "w", retry=True))  # back to queued: not finished
        cancel_me = self.ok(self.client.claim(queue, "w", 1))["jobs"]  # the keyed job
        self.ok(self.client.complete(cancel_me[0]["id"], "w"))
        extra = self.new_job(queue)
        self.ok(self.client.cancel(extra["id"]))
        m = self.metrics()
        self.assertEqual(self.value(m, "jobq_jobs_enqueued_total", queue=queue), 5,
                         "jobq_jobs_enqueued_total counts created jobs; an idempotent replay is not one")
        for state, want in (("succeeded", 2), ("dead", 1), ("cancelled", 1)):
            self.assertEqual(self.value(m, "jobq_jobs_finished_total", queue=queue, state=state), want,
                             f'jobq_jobs_finished_total{{queue, state="{state}"}}')

    def test_death_by_lease_expiry_counts(self):
        queue = unique()
        self.new_job(queue, max_attempts=1)
        self.claim_one(queue, "w", lease_seconds=1)
        time.sleep(1.05)
        self.assertEqual(self.ok(self.client.claim(queue, "w2"))["jobs"], [])
        self.assertEqual(self.value(self.metrics(), "jobq_jobs_finished_total", queue=queue, state="dead"), 1,
                         "a job that dies of an expired lease during a claim counts as finished, dead")

    def test_http_metrics_use_route_templates(self):
        queue = unique()
        before = self.metrics()
        job = self.new_job(queue)
        self.new_job(queue)
        for _ in range(3):
            self.ok(self.client.job(job["id"]))
        self.assertStatus(self.client.job(str(uuid.uuid4())), 404)
        self.assertStatus(self.client.get("/no/such/" + queue), 404)
        self.assertStatus(self.client.request("DELETE", f"/v1/queues/{queue}/stats"), 405)
        after = self.metrics()

        def delta(name, **labels):
            return self.value(after, name, **labels) - self.value(before, name, **labels)

        req = "jobq_http_requests_total"
        self.assertGreaterEqual(delta(req, method="POST", route="/v1/queues/{queue}/jobs", status="201"), 2)
        self.assertGreaterEqual(delta(req, method="GET", route="/v1/jobs/{id}", status="200"), 3)
        self.assertGreaterEqual(delta(req, method="GET", route="/v1/jobs/{id}", status="404"), 1)
        self.assertGreaterEqual(delta(req, method="GET", route="unmatched", status="404"), 1,
                                'a request that matches no route has route="unmatched"')
        self.assertGreaterEqual(delta(req, method="DELETE", route="/v1/queues/{queue}/stats", status="405"), 1,
                                "a 405 has the template of the path it matched")
        hist = "jobq_http_request_duration_seconds"
        self.assertGreaterEqual(delta(hist + "_count", method="GET", route="/v1/jobs/{id}"), 4)
        self.assertIn((hist + "_sum", frozenset({("method", "GET"), ("route", "/v1/jobs/{id}")})), after)
        self.assertIn((hist + "_bucket", frozenset({("method", "GET"), ("route", "/v1/jobs/{id}"), ("le", "+Inf")})),
                      after, f'{hist} is a histogram with a le="+Inf" bucket per method and route')
        for (name, labels) in after:
            route = dict(labels).get("route", "")
            self.assertNotIn(job["id"], route, f"{name}: route labels hold templates, not ids")
            self.assertNotIn(queue, route, f"{name}: route labels hold templates, not queue names")


class LogTest(JobqCase):
    def test_server_logs_json_lines_with_request_ids(self):
        proc, client = start_server(self, JOBQ_LOG_LEVEL="info")
        rid = unique("m5-request")
        self.assertStatus(client.post(f"/v1/queues/{unique()}/jobs", {"payload": {}}, headers={"X-Request-Id": rid}), 201)
        self.assertStatus(client.job(str(uuid.uuid4())), 404)

        def logged():
            return [r for r in proc.log_records() if rid in find_key(r, "request_id")]

        def access_logged():
            return [r for r in logged()
                    if any(isinstance(v, (int, float)) and not isinstance(v, bool) and v >= 0
                           for v in find_key(r, "duration_ms"))]

        self.wait_until(logged, 5, f"no log line carries request_id {rid!r}:\n{proc.output()}")
        self.wait_until(access_logged, 5, f"the access log line of request {rid!r} has no duration_ms number "
                                          f"(SPEC.md, Logs):\n{proc.output()}")
        for rec in proc.log_records():
            self.assertIn(level_of(rec), ("debug", "info", "warn", "warning", "error"),
                          f"every log line has a level: {rec}")

    def test_worker_logs_json_lines(self):
        queue = unique()
        proc = start_worker(self, queue, JOBQ_POLL_MS=50)
        job = self.new_job(queue, {"kind": "echo", "value": 1})
        self.wait_for_state(job["id"], "succeeded")
        self.assertTrue(proc.log_records(), "the worker logs")
        for rec in proc.log_records():
            self.assertIsNotNone(level_of(rec), f"every log line has a level: {rec}")


class InternalErrorTest(JobqCase):
    def test_a_lost_database_leaks_nothing_and_is_logged(self):
        proxy = PgProxy(self)
        proc, client = start_server(self, database_url=proxy.database_url, JOBQ_DB_TIMEOUT_MS=1000)
        job = self.ok(client.enqueue(unique()), 201)
        proxy.down()
        rid = unique("m5-fault")
        resp = client.get(f"/v1/jobs/{job['id']}", headers={"X-Request-Id": rid})
        self.assertIn(resp.status, (500, 503), f"a request while the database is gone: {resp}")
        err = self.assertError(resp, resp.status, "internal" if resp.status == 500 else "unavailable")
        message = err["message"].lower()
        for word in LEAK_WORDS + (str(proxy.port),):
            self.assertNotIn(word, message, f"a {resp.status} must not leak the internal error: {err['message']!r}")
        self.assertEqual(resp.headers.get("X-Request-Id"), rid)

        def error_logged():
            return [r for r in proc.log_records() if rid in find_key(r, "request_id") and level_of(r) == "error"]

        self.wait_until(error_logged, 5, f"a {resp.status} is logged at level error with request_id {rid!r}:\n"
                                         f"{proc.output()}")
        self.assertError(client.get("/readyz"), 503, "unavailable", "/readyz while the database is gone")
        self.assertEqual(self.ok(client.get("/healthz")), {"status": "ok"}, "/healthz does not touch the database")
        proxy.up()
        self.wait_until(lambda: client.get("/readyz").status == 200, 15, "/readyz never recovered")
        self.wait_until(lambda: client.job(job["id"]).status == 200, 15, "GET never recovered")


class ConfigTest(JobqCase):
    def assertRefused(self, var, env, name, secret=None):
        code, output = run_to_exit(self, var, **env)
        self.assertNotEqual(code, 0, f"{var} with {name}={env.get(name)!r} must exit non-zero:\n{output}")
        self.assertIn(name, output, f"the message must name {name}:\n{output}")
        if secret:
            self.assertNotIn(secret, output, f"the message must not print the database password:\n{output}")

    def test_server_refuses_bad_configuration(self):
        self.need("DATABASE_URL")
        url = os.environ["DATABASE_URL"]
        cases = [
            ("DATABASE_URL", None),
            ("JOBQ_ADDR", "nonsense"),
            ("JOBQ_ADDR", "127.0.0.1:http-ish"),
            ("JOBQ_LOG_LEVEL", "loud"),
            ("JOBQ_BACKOFF_SCALE_MS", "soon"),
            ("JOBQ_BACKOFF_SCALE_MS", "0"),
            ("JOBQ_SHUTDOWN_TIMEOUT_MS", "-1"),
            ("JOBQ_DB_TIMEOUT_MS", "0"),
            ("JOBQ_DB_TIMEOUT_MS", "1.5"),
        ]
        for name, value in cases:
            with self.subTest(f"{name}={value!r}"):
                # A port of its own: a server that wrongly starts must not hold the next one's.
                good = {"DATABASE_URL": url, "JOBQ_ADDR": f"127.0.0.1:{free_port()}"}
                self.assertRefused("JOBQ_SERVER_CMD", {**good, name: value}, name)

    def test_server_never_prints_the_password(self):
        self.need("DATABASE_URL")
        u = urllib.parse.urlsplit(os.environ["DATABASE_URL"])
        secret = "s3cret-" + unique("pw")
        netloc = f"{u.username or 'jobq'}:{secret}@{u.hostname}:{u.port or 5432}"
        with_secret = urllib.parse.urlunsplit(u._replace(netloc=netloc))
        self.assertRefused("JOBQ_SERVER_CMD", {"DATABASE_URL": with_secret, "JOBQ_ADDR": "bad"}, "JOBQ_ADDR", secret)
        unreachable = urllib.parse.urlunsplit(u._replace(netloc=f"jobq:{secret}@127.0.0.1:{free_port()}"))
        code, output = run_to_exit(self, "JOBQ_SERVER_CMD", timeout=15, DATABASE_URL=unreachable,
                                   JOBQ_ADDR=f"127.0.0.1:{free_port()}", JOBQ_DB_TIMEOUT_MS="1000")
        self.assertNotEqual(code, 0, f"a server that cannot reach its database at start-up exits non-zero:\n{output}")
        self.assertNotIn(secret, output, f"the message must not print the database password:\n{output}")

    def test_worker_refuses_bad_configuration(self):
        good = {"JOBQ_URL": f"http://127.0.0.1:{free_port()}", "JOBQ_QUEUE": unique()}
        cases = [
            ("JOBQ_URL", None),
            ("JOBQ_URL", "not a url"),
            ("JOBQ_QUEUE", None),
            ("JOBQ_QUEUE", "Not Valid"),
            ("JOBQ_WORKER_ID", "w" * 129),
            ("JOBQ_CONCURRENCY", "0"),
            ("JOBQ_CONCURRENCY", "101"),
            ("JOBQ_CONCURRENCY", "many"),
            ("JOBQ_LEASE_SECONDS", "0"),
            ("JOBQ_LEASE_SECONDS", "3601"),
            ("JOBQ_POLL_MS", "5"),
            ("JOBQ_SHUTDOWN_TIMEOUT_MS", "-1"),
            ("JOBQ_LOG_LEVEL", "verbose"),
        ]
        for name, value in cases:
            with self.subTest(f"{name}={value!r}"):
                self.assertRefused("JOBQ_WORKER_CMD", {**good, name: value}, name)


if __name__ == "__main__":
    unittest.main()
