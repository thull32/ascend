"""A small load generator for jobq's profiling milestone (Python 3.11+, standard library only).

It sends requests at a fixed rate for a fixed time, from a bounded pool of threads with
keep-alive connections, and prints throughput and latency percentiles per endpoint.

    python3 load.py --url http://127.0.0.1:18200 --rate 200 --duration 10 --mode cycle

Modes:
  enqueue  only enqueues (the write path and the idempotency index).
  cycle    each operation enqueues a job, claims one and completes it: the whole queue
           path, with claims contending for rows.

Keep runs short and small: it is for finding where the time goes (take a CPU profile of
the server while it runs), not for capacity planning. The rate is capped at 1000/s.
"""

import argparse
import http.client
import json
import random
import string
import sys
import threading
import time
import urllib.parse

MAX_RATE, MAX_THREADS, MAX_DURATION = 1000, 64, 120


class Conn:
    """A keep-alive connection that reconnects once if the server closed it."""

    def __init__(self, host, port):
        self.host, self.port, self.c = host, port, None

    def post(self, path, body):
        data = json.dumps(body).encode()
        for attempt in (1, 2):
            if self.c is None:
                self.c = http.client.HTTPConnection(self.host, self.port, timeout=10)
            try:
                self.c.request("POST", path, body=data, headers={"Content-Type": "application/json"})
                r = self.c.getresponse()
                return r.status, r.read()
            except (http.client.RemoteDisconnected, ConnectionResetError, BrokenPipeError):
                self.c.close()
                self.c = None
                if attempt == 2:
                    raise


def percentile(sorted_values, p):
    if not sorted_values:
        return float("nan")
    k = min(len(sorted_values) - 1, max(0, round(p / 100 * (len(sorted_values) - 1))))
    return sorted_values[k]


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--url", default="http://127.0.0.1:18200")
    ap.add_argument("--rate", type=int, default=100, help=f"operations per second (max {MAX_RATE})")
    ap.add_argument("--duration", type=float, default=5, help=f"seconds (max {MAX_DURATION})")
    ap.add_argument("--threads", type=int, default=8, help=f"concurrent connections (max {MAX_THREADS})")
    ap.add_argument("--mode", choices=("enqueue", "cycle"), default="enqueue")
    ap.add_argument("--queue", default="load-" + "".join(random.choices(string.ascii_lowercase, k=8)))
    ap.add_argument("--payload-bytes", type=int, default=100, help="size of each job's payload padding")
    args = ap.parse_args()
    if not (0 < args.rate <= MAX_RATE and 0 < args.threads <= MAX_THREADS and 0 < args.duration <= MAX_DURATION):
        sys.exit(f"keep it small: rate <= {MAX_RATE}, threads <= {MAX_THREADS}, duration <= {MAX_DURATION}")

    u = urllib.parse.urlsplit(args.url)
    total = int(args.rate * args.duration)
    pad = "x" * args.payload_bytes
    start = time.monotonic() + 0.1
    next_op, lock = [0], threading.Lock()
    latencies = {}  # endpoint -> [seconds]
    statuses = {}  # (endpoint, status) -> count
    late = [0]

    def record(endpoint, status, seconds):
        with lock:
            latencies.setdefault(endpoint, []).append(seconds)
            statuses[(endpoint, status)] = statuses.get((endpoint, status), 0) + 1

    def timed(conn, endpoint, path, body):
        t0 = time.monotonic()
        try:
            status, raw = conn.post(path, body)
        except OSError as e:
            record(endpoint, type(e).__name__, time.monotonic() - t0)
            return None
        record(endpoint, status, time.monotonic() - t0)
        return raw if status < 300 else None

    def run(worker_id):
        conn = Conn(u.hostname, u.port or 80)
        while True:
            with lock:
                i = next_op[0]
                next_op[0] += 1
            if i >= total:
                return
            due = start + i / args.rate
            wait = due - time.monotonic()
            if wait > 0:
                time.sleep(wait)
            elif wait < -0.05:
                with lock:
                    late[0] += 1  # the generator, not only the server, is falling behind
            timed(conn, "enqueue", f"/v1/queues/{args.queue}/jobs", {"payload": {"i": i, "pad": pad}})
            if args.mode == "cycle":
                raw = timed(conn, "claim", f"/v1/queues/{args.queue}/claim",
                            {"worker": f"load-{worker_id}", "limit": 1, "lease_seconds": 30})
                jobs = json.loads(raw)["jobs"] if raw else []
                for job in jobs:
                    timed(conn, "complete", f"/v1/jobs/{job['id']}/complete",
                          {"worker": f"load-{worker_id}", "result": {"ok": True}})

    print(f"{args.mode}: {total} operations at {args.rate}/s for {args.duration}s, "
          f"{args.threads} threads, queue {args.queue}", file=sys.stderr)
    threads = [threading.Thread(target=run, args=(n,), daemon=True) for n in range(args.threads)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    elapsed = time.monotonic() - start

    print(f"\n{'endpoint':<10} {'count':>7} {'per s':>8} {'p50 ms':>8} {'p90 ms':>8} {'p99 ms':>8} {'max ms':>8}")
    for endpoint, values in sorted(latencies.items()):
        values.sort()
        ms = [percentile(values, p) * 1000 for p in (50, 90, 99, 100)]
        print(f"{endpoint:<10} {len(values):>7} {len(values) / elapsed:>8.1f} "
              + " ".join(f"{v:>8.2f}" for v in ms))
    print("\nstatuses: " + ", ".join(f"{e} {s}: {n}" for (e, s), n in sorted(statuses.items(), key=str)))
    if late[0]:
        print(f"warning: {late[0]} operations started more than 50 ms late; "
              "add --threads or lower --rate, or the latencies above understate the server's", file=sys.stderr)
    errors = sum(n for (_, s), n in statuses.items() if not (isinstance(s, int) and s < 300))
    sys.exit(1 if errors else 0)


if __name__ == "__main__":
    main()
