"""Milestone 2: the HTTP API. Every endpoint, validation, error mapping, request ids, body limits.

Runs against the server at JOBQ_URL, started with JOBQ_BACKOFF_SCALE_MS=20 (or the value
of JOBQ_BACKOFF_SCALE_MS in this suite's environment). Any store will do: in memory or
Postgres.
"""

import datetime as dt
import decimal
import json
import time
import unittest
import uuid

from harness import (BACKOFF_SCALE_MS, REQUEST_ID_RE, JobqCase, ms, parse_time, rfc3339, unique)
from harness import setUpModule  # noqa: F401 (unittest calls it: is a server running?)


class EnqueueTest(JobqCase):
    def test_enqueue_returns_201_and_a_queued_job_with_defaults(self):
        queue = unique()
        resp = self.client.enqueue(queue, {"kind": "echo", "value": [1, 2]})
        self.assertStatus(resp, 201)
        self.assertTrue(resp.headers.get("Content-Type", "").startswith("application/json"),
                        "a JSON response has Content-Type application/json")
        job = resp.json()
        self.assertJob(job, queue=queue, state="queued", payload={"kind": "echo", "value": [1, 2]},
                       result=None, last_error=None, attempt=0, max_attempts=5, priority=0,
                       lease_expires_at=None, worker=None)
        self.assertEqual(resp.headers.get("Location"), f"/v1/jobs/{job['id']}",
                         "a 201 has a Location header naming the new job")
        self.assertEqual(job["run_at"], job["created_at"], "run_at defaults to created_at (one reading of the clock)")
        self.assertEqual(job["updated_at"], job["created_at"], "a new job's updated_at is its created_at")
        now = dt.datetime.now(dt.timezone.utc)
        self.assertLess(abs(parse_time(job["created_at"]) - now), dt.timedelta(minutes=5),
                        "created_at is the server's current time")

    def test_enqueue_with_every_member(self):
        job = self.new_job(unique(), {"n": 1}, run_at="2031-01-02T03:04:05.5+02:00", max_attempts=20, priority=-100)
        self.assertJob(job, max_attempts=20, priority=-100)
        self.assertEqual(parse_time(job["run_at"]), dt.datetime(2031, 1, 2, 1, 4, 5, 500000, dt.timezone.utc),
                         "run_at is returned in UTC")

    def test_run_at_is_truncated_to_microseconds(self):
        job = self.new_job(unique(), run_at="2031-01-02T03:04:05.123456789Z")
        self.assertEqual(parse_time(job["run_at"]), dt.datetime(2031, 1, 2, 3, 4, 5, 123456, dt.timezone.utc))

    def test_null_optional_members_mean_absent(self):
        job = self.new_job(unique(), run_at=None, max_attempts=None, priority=None)
        self.assertJob(job, max_attempts=5, priority=0)
        self.assertEqual(job["run_at"], job["created_at"])

    def test_get_returns_the_job(self):
        job = self.new_job(unique(), {"x": "y"})
        self.assertEqual(self.ok(self.client.job(job["id"])), job)

    def test_json_values_come_back_exactly(self):
        # Compared as values: spelling may change, but numbers must not be rounded to doubles.
        exact = b'{"big": 123456789012345678901234567890, "precise": 3.1415926535897932384626433, ' \
                b'"neg": -0.000000000000000000001, "nested": [{"s": "caf\\u00e9 \\ud83d\\ude00"}, true, null]}'
        want = json.loads(exact, parse_float=decimal.Decimal)
        queue = unique()
        resp = self.client.post(f"/v1/queues/{queue}/jobs", raw=b'{"payload": ' + exact + b"}")
        self.assertStatus(resp, 201)
        self.assertEqual(json.loads(resp.body, parse_float=decimal.Decimal)["payload"], want,
                         "payload comes back with the same value: no number is rounded")
        got = json.loads(self.client.job(resp.json()["id"]).body, parse_float=decimal.Decimal)
        self.assertEqual(got["payload"], want, "GET returns the payload with the same value")
        job = self.claim_one(queue)
        done = self.client.post(f"/v1/jobs/{job['id']}/complete", raw=b'{"worker": "w1", "result": ' + exact + b"}")
        self.assertStatus(done, 200)
        self.assertEqual(json.loads(done.body, parse_float=decimal.Decimal)["result"], want,
                         "result comes back with the same value: no number is rounded")

    def test_get_unknown_or_malformed_id_is_404(self):
        for job_id in (str(uuid.uuid4()), "not-a-uuid", "123"):
            self.assertError(self.client.job(job_id), 404, "not_found", f"GET /v1/jobs/{job_id}")

    def test_times_are_rfc3339_utc(self):
        queue = unique()
        self.new_job(queue)
        job = self.claim_one(queue)
        for k in ("run_at", "created_at", "updated_at", "lease_expires_at"):
            parse_time(job[k])  # raises with a clear message


class ValidationTest(JobqCase):
    def test_bad_enqueue_bodies_are_400(self):
        cases = {
            "missing payload": b'{"priority": 1}',
            "payload null": b'{"payload": null}',
            "payload an array": b'{"payload": [1]}',
            "payload a string": b'{"payload": "{}"}',
            "payload a number": b'{"payload": 3}',
            "max_attempts 0": b'{"payload": {}, "max_attempts": 0}',
            "max_attempts 21": b'{"payload": {}, "max_attempts": 21}',
            "max_attempts a string": b'{"payload": {}, "max_attempts": "5"}',
            "max_attempts a fraction": b'{"payload": {}, "max_attempts": 2.5}',
            "priority -101": b'{"payload": {}, "priority": -101}',
            "priority 101": b'{"payload": {}, "priority": 101}',
            "priority a bool": b'{"payload": {}, "priority": true}',
            "run_at not a time": b'{"payload": {}, "run_at": "tomorrow"}',
            "run_at without an offset": b'{"payload": {}, "run_at": "2030-01-01T00:00:00"}',
            "run_at a number": b'{"payload": {}, "run_at": 1700000000}',
            "unknown member": b'{"payload": {}, "colour": "red"}',
            "member named twice": b'{"payload": {}, "payload": {"a": 1}}',
            "member in another case": b'{"Payload": {}}',
            "malformed JSON": b'{"payload": {}',
            "trailing data": b'{"payload": {}} {"payload": {}}',
            "trailing brace": b'{"payload": {}}}',
            "an array": b'[{"payload": {}}]',
            "null": b'null',
            "empty body": b'',
        }
        queue = unique()
        for name, raw in cases.items():
            with self.subTest(name):
                self.assertError(self.client.post(f"/v1/queues/{queue}/jobs", raw=raw), 400, "invalid_request", name)
        stats = self.ok(self.client.stats(queue))
        self.assertEqual(stats["queued"], 0, "a rejected request creates nothing")

    def test_queue_names(self):
        for name in ("Upper", "-dash-first", "_underscore-first", "dot.ted", "a" * 64, "sp%20ace", "caf%C3%A9"):
            with self.subTest(name):
                self.assertError(self.client.enqueue(name), 400, "invalid_request", f"queue {name!r}")
                self.assertError(self.client.stats(name), 400, "invalid_request", f"stats of queue {name!r}")
                self.assertError(self.client.claim(name, "w"), 400, "invalid_request", f"claim on queue {name!r}")
        for name in ("0", "a_b-c", "z" * 63, unique()):
            with self.subTest(name):
                self.assertStatus(self.client.enqueue(name), 201, f"queue {name!r} is valid")

    def test_bad_claim_bodies_are_400(self):
        queue = unique()
        cases = {
            "missing worker": {"limit": 1, "lease_seconds": 30},
            "empty worker": {"worker": "", "limit": 1, "lease_seconds": 30},
            "worker too long": {"worker": "w" * 129, "limit": 1, "lease_seconds": 30},
            "worker a number": {"worker": 7, "limit": 1, "lease_seconds": 30},
            "missing limit": {"worker": "w", "lease_seconds": 30},
            "limit 0": {"worker": "w", "limit": 0, "lease_seconds": 30},
            "limit 101": {"worker": "w", "limit": 101, "lease_seconds": 30},
            "missing lease_seconds": {"worker": "w", "limit": 1},
            "lease_seconds 0": {"worker": "w", "limit": 1, "lease_seconds": 0},
            "lease_seconds 3601": {"worker": "w", "limit": 1, "lease_seconds": 3601},
            "unknown member": {"worker": "w", "limit": 1, "lease_seconds": 30, "queue": queue},
        }
        for name, body in cases.items():
            with self.subTest(name):
                self.assertError(self.client.post(f"/v1/queues/{queue}/claim", body), 400, "invalid_request", name)
        self.assertStatus(self.client.claim(queue, "w" * 128, 100, 3600), 200, "the largest valid claim")

    def test_bad_lease_bodies_are_400(self):
        queue = unique()
        self.new_job(queue)
        job = self.claim_one(queue)
        path = f"/v1/jobs/{job['id']}"
        cases = {
            "heartbeat": {
                "missing worker": {"lease_seconds": 30},
                "missing lease_seconds": {"worker": "w1"},
                "lease_seconds 0": {"worker": "w1", "lease_seconds": 0},
                "lease_seconds a string": {"worker": "w1", "lease_seconds": "30"},
                "unknown member": {"worker": "w1", "lease_seconds": 30, "extra": 1},
            },
            "complete": {
                "missing worker": {"result": 1},
                "worker null": {"worker": None},
                "unknown member": {"worker": "w1", "output": 1},
            },
            "fail": {
                "missing error": {"worker": "w1"},
                "empty error": {"worker": "w1", "error": ""},
                "error not a string": {"worker": "w1", "error": {"msg": "x"}},
                "retry not a bool": {"worker": "w1", "error": "x", "retry": "no"},
                "missing worker": {"error": "x"},
            },
        }
        for action, bodies in cases.items():
            for name, body in bodies.items():
                with self.subTest(f"{action}: {name}"):
                    self.assertError(self.client.post(f"{path}/{action}", body), 400, "invalid_request",
                                     f"{action} with {name}")
        self.assertJob(self.ok(self.client.job(job["id"])), state="running", attempt=1)

    def test_errors_are_checked_in_the_spec_order(self):
        queue = unique()
        self.new_job(queue)
        job = self.claim_one(queue)
        unknown = f"/v1/jobs/{uuid.uuid4()}/complete"
        mine = f"/v1/jobs/{job['id']}/complete"
        big = b'{"worker": "w1", "result": "' + b"x" * 70000 + b'"}'
        self.assertError(self.client.post(unknown, raw=big, content_type="text/plain"), 415,
                         "unsupported_media_type", "415 before 413")
        self.assertError(self.client.post(unknown, raw=big), 413, "payload_too_large", "413 before 400")
        self.assertError(self.client.post(unknown, {"result": 1}), 400, "invalid_request", "400 before 404")
        self.assertError(self.client.post(unknown, {"worker": "w1"}), 404, "not_found", "404 before 409")
        self.assertError(self.client.post(mine, {"worker": "someone-else"}), 409, "lease_lost")


class BodyTest(JobqCase):
    def test_content_type_must_be_json(self):
        queue = unique()
        path = f"/v1/queues/{queue}/jobs"
        body = b'{"payload": {}}'
        for ctype in (None, "text/plain", "application/x-www-form-urlencoded", "application/jsonx"):
            with self.subTest(ctype):
                self.assertError(self.client.post(path, raw=body, content_type=ctype), 415,
                                 "unsupported_media_type", f"Content-Type {ctype!r}")
        for ctype in ("application/json; charset=utf-8", "Application/JSON"):
            with self.subTest(ctype):
                self.assertStatus(self.client.post(path, raw=body, content_type=ctype), 201, f"Content-Type {ctype!r}")

    def test_body_limit_is_64_kib(self):
        queue = unique()
        path = f"/v1/queues/{queue}/jobs"

        def body_of(size):
            head, tail = b'{"payload": {"pad": "', b'"}}'
            return head + b"x" * (size - len(head) - len(tail)) + tail

        self.assertStatus(self.client.post(path, raw=body_of(65536)), 201, "a body of exactly 65,536 bytes")
        self.assertError(self.client.post(path, raw=body_of(65537)), 413, "payload_too_large",
                         "a body of 65,537 bytes")

    def test_ignores_body_where_none_is_taken(self):
        job = self.new_job(unique())
        resp = self.client.request("GET", f"/v1/jobs/{job['id']}", raw=b"not json", content_type="text/plain")
        self.assertStatus(resp, 200, "GET ignores a body and its Content-Type")
        resp = self.client.request("DELETE", f"/v1/jobs/{job['id']}", raw=b"not json", content_type="text/plain")
        self.assertStatus(resp, 200, "DELETE ignores a body and its Content-Type")


class RequestIdTest(JobqCase):
    def test_generated_when_absent(self):
        ids = set()
        for resp in (self.client.get("/healthz"), self.client.get("/healthz"), self.client.enqueue(unique())):
            rid = resp.headers.get("X-Request-Id")
            self.assertIsNotNone(rid, f"{resp.method} {resp.path} has no X-Request-Id")
            self.assertRegex(rid, REQUEST_ID_RE, "a generated request id follows the spec's rule")
            ids.add(rid)
        self.assertEqual(len(ids), 3, "every request gets its own id")

    def test_echoed_when_sane(self):
        for rid in ("abc", "req-123_x.y", "A" * 128):
            with self.subTest(rid):
                resp = self.client.get("/healthz", headers={"X-Request-Id": rid})
                self.assertEqual(resp.headers.get("X-Request-Id"), rid, "a sane X-Request-Id is echoed")

    def test_replaced_when_not_sane(self):
        for rid in ("A" * 129, "has space", "semi;colon", "quote\"", "slash/"):
            with self.subTest(rid):
                resp = self.client.get("/healthz", headers={"X-Request-Id": rid})
                got = resp.headers.get("X-Request-Id")
                self.assertNotEqual(got, rid, "an X-Request-Id that breaks the rule is not echoed")
                self.assertRegex(got or "", REQUEST_ID_RE, "and is replaced by a generated one")

    def test_on_every_kind_of_response(self):
        queue = unique()
        responses = [
            self.client.job(str(uuid.uuid4())),
            self.client.enqueue("BAD"),
            self.client.post(f"/v1/queues/{queue}/jobs", raw=b"{}", content_type="text/plain"),
            self.client.post(f"/v1/queues/{queue}/jobs", raw=b"x" * 70000),
            self.client.get("/no/such/route"),
            self.client.request("PUT", f"/v1/queues/{queue}/stats"),
            self.client.get("/readyz"),
        ]
        for resp in responses:
            with self.subTest(f"{resp.method} {resp.path} -> {resp.status}"):
                self.assertRegex(resp.headers.get("X-Request-Id") or "", REQUEST_ID_RE,
                                 f"{resp.method} {resp.path} ({resp.status}) has an X-Request-Id")


class RoutingTest(JobqCase):
    def test_unknown_routes_are_404(self):
        for path in ("/", "/v1", "/v1/jobs", "/v1/queues/q", "/v1/jobs/x/y/z", "/v2/queues/q/stats"):
            with self.subTest(path):
                self.assertError(self.client.get(path), 404, "not_found", f"GET {path}")

    def test_wrong_method_is_405_with_allow(self):
        job_path = f"/v1/jobs/{uuid.uuid4()}"
        cases = [
            ("PUT", job_path, {"GET", "DELETE"}),
            ("POST", job_path, {"GET", "DELETE"}),
            ("GET", "/v1/queues/q/jobs", {"POST"}),
            ("DELETE", "/v1/queues/q/stats", {"GET"}),
            ("GET", f"{job_path}/heartbeat", {"POST"}),
            ("POST", "/healthz", {"GET"}),
        ]
        for method, path, allowed in cases:
            with self.subTest(f"{method} {path}"):
                resp = self.client.request(method, path)
                self.assertError(resp, 405, "method_not_allowed", f"{method} {path}")
                allow = {m.strip().upper() for m in resp.headers.get("Allow", "").split(",") if m.strip()}
                self.assertEqual(allow - {"HEAD"}, allowed, f"Allow header of {method} {path}")


class IdempotencyTest(JobqCase):
    def enqueue_raw(self, queue, raw, key):
        return self.client.post(f"/v1/queues/{queue}/jobs", raw=raw, headers={"Idempotency-Key": key})

    def test_same_key_and_body_returns_the_original_job(self):
        queue, key = unique(), unique("key")
        raw = b'{"payload": {"order": 17}, "priority": 3}'
        first = self.enqueue_raw(queue, raw, key)
        self.assertStatus(first, 201, "first use of the key")
        again = self.enqueue_raw(queue, raw, key)
        self.assertStatus(again, 200, "the same key and body again")
        self.assertEqual(again.json(), first.json(), "a replay returns the original job")
        self.assertEqual(self.ok(self.client.stats(queue))["queued"], 1, "a replay creates nothing")

    def test_replay_shows_the_job_as_it_is_now(self):
        queue, key = unique(), unique("key")
        raw = b'{"payload": {}}'
        job = self.enqueue_raw(queue, raw, key).json()
        self.ok(self.client.cancel(job["id"]))
        again = self.ok(self.enqueue_raw(queue, raw, key))
        self.assertJob(again, id=job["id"], state="cancelled")

    def test_same_key_different_body_is_409(self):
        queue, key = unique(), unique("key")
        self.assertStatus(self.enqueue_raw(queue, b'{"payload": {"a": 1}}', key), 201)
        for name, raw in (("another payload", b'{"payload": {"a": 2}}'),
                          ("another priority", b'{"payload": {"a": 1}, "priority": 1}'),
                          ("only whitespace differs", b'{"payload": {"a":1}}')):
            with self.subTest(name):
                self.assertError(self.enqueue_raw(queue, raw, key), 409, "idempotency_conflict", name)

    def test_keys_are_scoped_to_the_queue(self):
        key, raw = unique("key"), b'{"payload": {}}'
        a = self.enqueue_raw(unique(), raw, key)
        b = self.enqueue_raw(unique(), raw, key)
        self.assertStatus(a, 201)
        self.assertStatus(b, 201, "the same key on another queue is unrelated")
        self.assertNotEqual(a.json()["id"], b.json()["id"])

    def test_bad_keys_are_400(self):
        queue = unique()
        for key in ("k" * 129, "has space", "tab\there", "café".encode("utf-8").decode("latin-1")):
            with self.subTest(key):
                self.assertError(self.enqueue_raw(queue, b'{"payload": {}}', key), 400, "invalid_request",
                                 f"Idempotency-Key {key!r}")
        self.assertStatus(self.enqueue_raw(queue, b'{"payload": {}}', "~" * 128), 201, "128 visible characters")

    def test_empty_key_is_no_key(self):
        queue = unique()
        a = self.enqueue_raw(queue, b'{"payload": {}}', "")
        b = self.enqueue_raw(queue, b'{"payload": {}}', "")
        self.assertStatus(a, 201)
        self.assertStatus(b, 201, "an empty Idempotency-Key is the same as none")

    def test_invalid_body_records_nothing(self):
        queue, key = unique(), unique("key")
        self.assertError(self.enqueue_raw(queue, b'{"payload": {}, "priority": 1000}', key), 400, "invalid_request")
        self.assertStatus(self.enqueue_raw(queue, b'{"payload": {}}', key), 201,
                          "a key whose first request was invalid is still unused")


class CancelTest(JobqCase):
    def test_cancel_a_queued_job(self):
        job = self.new_job(unique())
        cancelled = self.ok(self.client.cancel(job["id"]))
        self.assertJob(cancelled, id=job["id"], state="cancelled", worker=None)
        self.assertGreaterEqual(parse_time(cancelled["updated_at"]), parse_time(job["updated_at"]))
        self.assertError(self.client.cancel(job["id"]), 409, "not_cancellable", "cancelling twice")

    def test_cannot_cancel_running_or_finished(self):
        queue = unique()
        self.new_job(queue)
        job = self.claim_one(queue)
        self.assertError(self.client.cancel(job["id"]), 409, "not_cancellable", "cancel a running job")
        self.ok(self.client.complete(job["id"], "w1"))
        self.assertError(self.client.cancel(job["id"]), 409, "not_cancellable", "cancel a succeeded job")

    def test_cancel_unknown_is_404(self):
        self.assertError(self.client.cancel(str(uuid.uuid4())), 404, "not_found")
        self.assertError(self.client.cancel("nope"), 404, "not_found")


class ClaimTest(JobqCase):
    def test_empty_queue_gives_empty_list(self):
        resp = self.ok(self.client.claim(unique(), "w"))
        self.assertEqual(resp, {"jobs": []}, "a claim that finds nothing returns {\"jobs\": []}")

    def test_claim_hands_out_jobs(self):
        queue = unique()
        job = self.new_job(queue, {"a": 1})
        claimed = self.ok(self.client.claim(queue, "w-7", 5, 45))["jobs"]
        self.assertEqual(len(claimed), 1)
        got = claimed[0]
        self.assertJob(got, id=job["id"], state="running", attempt=1, worker="w-7", payload={"a": 1},
                       last_error=None, run_at=job["run_at"], created_at=job["created_at"])
        self.assertLease(got, 45)
        self.assertEqual(self.ok(self.client.job(job["id"])), got, "GET shows what the claim returned")
        self.assertEqual(self.ok(self.client.claim(queue, "w-8", 5, 45))["jobs"], [],
                         "a running job with a live lease is not claimed again")

    def test_limit_is_respected(self):
        queue = unique()
        for _ in range(5):
            self.new_job(queue)
        self.assertEqual(len(self.ok(self.client.claim(queue, "w", 3))["jobs"]), 3)
        self.assertEqual(len(self.ok(self.client.claim(queue, "w", 3))["jobs"]), 2)

    def test_claim_order(self):
        queue = unique()
        base = dt.datetime.now(dt.timezone.utc).replace(microsecond=0) - dt.timedelta(hours=1)

        def at(seconds, priority=0):
            return self.new_job(queue, run_at=rfc3339(base + dt.timedelta(seconds=seconds)), priority=priority)

        a = at(2)
        b = at(1)
        c = at(3, priority=5)
        d = at(1)  # same priority and run_at as b, created later
        e = at(0, priority=-1)
        self.new_job(queue, run_at=rfc3339(dt.datetime.now(dt.timezone.utc) + dt.timedelta(hours=1)), priority=100)
        cancelled = at(0, priority=50)
        self.ok(self.client.cancel(cancelled["id"]))
        got = [j["id"] for j in self.ok(self.client.claim(queue, "w", 10))["jobs"]]
        want = [c["id"], b["id"], d["id"], a["id"], e["id"]]
        self.assertEqual(got, want, "claim order is priority desc, run_at, created_at; "
                                    "future and cancelled jobs are not ready")

    def test_other_queues_are_untouched(self):
        mine, other = unique(), unique()
        self.new_job(other)
        self.assertEqual(self.ok(self.client.claim(mine, "w", 10))["jobs"], [])
        self.assertEqual(len(self.ok(self.client.claim(other, "w", 10))["jobs"]), 1)


class LeaseTest(JobqCase):
    """Heartbeat, complete and fail need a live lease held by the worker."""

    def running_job(self, lease_seconds=30, **fields):
        queue = unique()
        self.new_job(queue, **fields)
        return queue, self.claim_one(queue, "w1", lease_seconds)

    def test_heartbeat_extends_the_lease_from_now(self):
        _, job = self.running_job(30)
        beat = self.ok(self.client.heartbeat(job["id"], "w1", 600))
        self.assertJob(beat, state="running", worker="w1", attempt=1)
        self.assertLease(beat, 600)
        self.assertGreaterEqual(parse_time(beat["updated_at"]), parse_time(job["updated_at"]))
        short = self.ok(self.client.heartbeat(job["id"], "w1", 1))
        self.assertLease(short, 1)

    def test_only_the_lease_holder_may_act(self):
        _, job = self.running_job()
        jid = job["id"]
        self.assertError(self.client.heartbeat(jid, "w2"), 409, "lease_lost", "heartbeat by another worker")
        self.assertError(self.client.complete(jid, "w2"), 409, "lease_lost", "complete by another worker")
        self.assertError(self.client.fail(jid, "w2"), 409, "lease_lost", "fail by another worker")
        self.assertEqual(self.ok(self.client.job(jid)), job, "refused requests change nothing")

    def test_no_lease_on_a_queued_job(self):
        job = self.new_job(unique())
        self.assertError(self.client.heartbeat(job["id"], "w1"), 409, "lease_lost", "heartbeat on a queued job")
        self.assertError(self.client.complete(job["id"], "w1"), 409, "lease_lost", "complete on a queued job")
        self.assertError(self.client.fail(job["id"], "w1"), 409, "lease_lost", "fail on a queued job")

    def test_unknown_job_is_404(self):
        jid = str(uuid.uuid4())
        self.assertError(self.client.heartbeat(jid, "w1"), 404, "not_found")
        self.assertError(self.client.complete(jid, "w1"), 404, "not_found")
        self.assertError(self.client.fail(jid, "w1"), 404, "not_found")

    def test_complete(self):
        _, job = self.running_job()
        done = self.ok(self.client.complete(job["id"], "w1", result={"sent": True, "n": [1, 2]}))
        self.assertJob(done, state="succeeded", result={"sent": True, "n": [1, 2]}, worker=None,
                       lease_expires_at=None, attempt=1, last_error=None)
        self.assertError(self.client.complete(job["id"], "w1"), 409, "lease_lost", "completing twice")
        self.assertError(self.client.heartbeat(job["id"], "w1"), 409, "lease_lost", "heartbeat after complete")

    def test_complete_without_result(self):
        for body in ({}, {"result": None}):
            with self.subTest(body):
                _, job = self.running_job()
                done = self.ok(self.client.complete(job["id"], "w1", **body))
                self.assertJob(done, state="succeeded", result=None)

    def test_complete_with_scalar_result(self):
        _, job = self.running_job()
        self.assertJob(self.ok(self.client.complete(job["id"], "w1", result="ok")), result="ok")

    def test_fail_without_retry_is_dead(self):
        _, job = self.running_job()
        dead = self.ok(self.client.fail(job["id"], "w1", "bad address", retry=False))
        self.assertJob(dead, state="dead", last_error="bad address", worker=None, lease_expires_at=None,
                       attempt=1, run_at=job["run_at"])
        self.assertError(self.client.fail(job["id"], "w1"), 409, "lease_lost", "failing a dead job")

    def test_expired_lease_is_lost(self):
        queue, job = self.running_job(lease_seconds=1, max_attempts=2)
        self.sleep_past_lease(job)
        self.assertError(self.client.heartbeat(job["id"], "w1"), 409, "lease_lost",
                         "heartbeat after the lease expired, even though no one else claimed the job")
        self.assertError(self.client.complete(job["id"], "w1"), 409, "lease_lost", "complete after the lease expired")
        still = self.ok(self.client.job(job["id"]))
        self.assertJob(still, state="running", worker="w1", attempt=1)
        # Expiry is lazy: the next claim takes the job back.
        again = self.claim_one(queue, "w2", 30)
        self.assertJob(again, id=job["id"], state="running", worker="w2", attempt=2, last_error="lease expired")
        self.assertError(self.client.complete(job["id"], "w1"), 409, "lease_lost", "the old worker after a re-claim")
        self.assertJob(self.ok(self.client.complete(job["id"], "w2", result=1)), state="succeeded", result=1,
                       last_error="lease expired")

    def test_expired_lease_on_last_attempt_is_dead(self):
        queue, job = self.running_job(lease_seconds=1, max_attempts=1)
        self.sleep_past_lease(job)
        self.assertEqual(self.ok(self.client.claim(queue, "w2", 10))["jobs"], [],
                         "a job whose lease expired on its last attempt is not handed out")
        self.assertJob(self.ok(self.client.job(job["id"])), state="dead", last_error="lease expired",
                       attempt=1, worker=None, lease_expires_at=None)
        self.assertEqual(self.ok(self.client.stats(queue))["dead"], 1)

    def sleep_past_lease(self, job):
        time.sleep(ms(parse_time(job["lease_expires_at"]) - parse_time(job["updated_at"])) / 1000 + 0.05)


class BackoffTest(JobqCase):
    def test_retry_backs_off_exponentially(self):
        queue = unique()
        job = self.new_job(queue, max_attempts=4)
        for attempt in (1, 2, 3):
            claimed = self.claim_one(queue, "w1")
            self.assertJob(claimed, id=job["id"], attempt=attempt)
            failed = self.ok(self.client.fail(job["id"], "w1", f"error {attempt}"))
            self.assertJob(failed, state="queued", last_error=f"error {attempt}", worker=None,
                           lease_expires_at=None, attempt=attempt)
            delay = ms(parse_time(failed["run_at"]) - parse_time(failed["updated_at"]))
            want = BACKOFF_SCALE_MS * 2 ** (attempt - 1)
            self.assertEqual(delay, want,
                             f"after attempt {attempt} fails, run_at - updated_at should be "
                             f"min(2^(attempt-1), 300) x JOBQ_BACKOFF_SCALE_MS = {want} ms; got {delay} ms "
                             f"(is the server running with JOBQ_BACKOFF_SCALE_MS={BACKOFF_SCALE_MS}?)")
            self.assertEqual(self.ok(self.client.claim(queue, "w1"))["jobs"], [],
                             "a job backing off is not ready before its run_at")
            time.sleep(delay / 1000 + 0.03)
        claimed = self.claim_one(queue, "w1")
        dead = self.ok(self.client.fail(claimed["id"], "w1", "final", retry=True))
        self.assertJob(dead, state="dead", attempt=4, last_error="final")
        self.assertEqual(dead["run_at"], claimed["run_at"], "a dead job's run_at is unchanged")

    def test_last_error_survives_success(self):
        queue = unique()
        job = self.new_job(queue)
        self.claim_one(queue, "w1")
        self.ok(self.client.fail(job["id"], "w1", "transient"))
        time.sleep(BACKOFF_SCALE_MS / 1000 + 0.03)
        self.claim_one(queue, "w1")
        self.assertJob(self.ok(self.client.complete(job["id"], "w1")), state="succeeded", last_error="transient",
                       attempt=2)


class StatsTest(JobqCase):
    def test_counts_by_state(self):
        queue = unique()
        self.assertEqual(self.ok(self.client.stats(queue)),
                         {"queued": 0, "running": 0, "succeeded": 0, "dead": 0, "cancelled": 0},
                         "an unknown queue has all five counts, zero")
        jobs = [self.new_job(queue) for _ in range(5)]
        self.ok(self.client.cancel(jobs[0]["id"]))
        claimed = self.ok(self.client.claim(queue, "w", 3))["jobs"]
        self.ok(self.client.complete(claimed[0]["id"], "w"))
        self.ok(self.client.fail(claimed[1]["id"], "w", retry=False))
        self.assertEqual(self.ok(self.client.stats(queue)),
                         {"queued": 1, "running": 1, "succeeded": 1, "dead": 1, "cancelled": 1})


class HealthTest(JobqCase):
    def test_healthz(self):
        self.assertEqual(self.ok(self.client.get("/healthz")), {"status": "ok"})

    def test_readyz(self):
        self.assertEqual(self.ok(self.client.get("/readyz")), {"status": "ok"})


if __name__ == "__main__":
    unittest.main()
