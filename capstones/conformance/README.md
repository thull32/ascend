# The jobq conformance suite

A black-box check of [`SPEC.md`](../SPEC.md), one file per milestone, in Python 3.11+ with the
standard library only. It speaks HTTP to your server and starts, signals and reads the output of your
programs, so it works the same for any language.

| File | Milestone | Needs |
|---|---|---|
| `m2_http.py` | 2: every endpoint, validation, errors, request ids, body limits | a running server |
| `m3_store.py` | 3: concurrent claims and idempotency, restarts, database timeouts | a running server; `JOBQ_SERVER_CMD`, `DATABASE_URL` |
| `m4_worker.py` | 4: the worker, graceful shutdown of both programs | a running server; `JOBQ_SERVER_CMD`, `JOBQ_WORKER_CMD`, `DATABASE_URL` |
| `m5_production.py` | 5: metrics, JSON logs, configuration, errors that leak nothing | a running server; all three |
| `load.py` | 5: a load generator for the profiling write-up (not a test) | a running server |

## Running a milestone

Start your server with a fast backoff, then run the file from this directory:

```sh
# terminal 1: the server under test (its own README says how; this is the Go reference)
DATABASE_URL=postgres://jobq:jobq@127.0.0.1:5440/jobq JOBQ_ADDR=127.0.0.1:18200 \
  JOBQ_BACKOFF_SCALE_MS=20 ./bin/jobq

# terminal 2
cd capstones/conformance
export JOBQ_URL=http://127.0.0.1:18200
export DATABASE_URL=postgres://jobq:jobq@127.0.0.1:5440/jobq
export JOBQ_SERVER_CMD=/abs/path/to/bin/jobq JOBQ_WORKER_CMD=/abs/path/to/bin/jobq-worker
python3 -m unittest -v m2_http          # or m3_store, m4_worker, m5_production
python3 -m unittest -v m2_http.IdempotencyTest.test_same_key_different_body_is_409   # one test
```

Each project's `make conformance M=m2` does the same against the server its `make run` started.

The environment the suite reads:

| Variable | Default | Meaning |
|---|---|---|
| `JOBQ_URL` | `http://127.0.0.1:18200` | the running server under test |
| `JOBQ_BACKOFF_SCALE_MS` | `20` | the backoff base that server was started with |
| `JOBQ_SERVER_CMD` | | the command that starts your server (split like a shell would, run without one) |
| `JOBQ_WORKER_CMD` | | the command that starts your worker |
| `DATABASE_URL` | | the database for the servers the suite starts itself; a URL, `postgres://user:password@host:port/db` (the same as the running server's is fine) |
| `JOBQ_TEST_PORTS` | `18250-18299` | the ports the suite may bind for its own servers and proxies, on 127.0.0.1 |
| `JOBQ_REQUIRE_ALL` | unset | `1` makes a test that needs a variable you did not set fail instead of skip (`ci.sh` sets it) |

Point the two commands at **built binaries** (`make build` does it), not `go run` or `cargo run`.
The suite signals the process it started and reads that process's exit status:

- `go run` starts your program as a child. SIGTERM kills `go run` itself (it does not pass the
  signal on), so the suite sees a death by signal instead of your exit 0, and your program carries on
  orphaned, still holding its port.
- `cargo run` on Linux and macOS replaces itself with your program once it is built, so the signal
  does reach your program. But it compiles first whenever anything changed, and the suite times
  start-up (30 s for a server to answer `/healthz`; a worker is expected to be working at once), and
  a build that fails exits with cargo's status, not your program's. (On Windows it runs your program
  as a child, like `go run`.)

**No server, no pass.** Before anything else the suite checks, once, that a server answers at
`JOBQ_URL`. If none does, the run fails at once with one error that names the URL it tried (the
other files are skipped with a pointer to it), and exits non-zero:

```
ERROR: setUpModule (m2_http)
AssertionError: no jobq server answers at JOBQ_URL=http://127.0.0.1:18200 (ConnectionRefusedError: ...).
The suite tests a running server: start yours first, with JOBQ_BACKOFF_SCALE_MS=20 (in your project,
`make run` in another terminal), or set JOBQ_URL to where it listens. ...
FAILED (errors=1, skipped=3)
```

If your server was started and still is not listening, it probably exited at start-up: read its
output.

**Skips say what would run them.** A test that needs `JOBQ_SERVER_CMD`, `JOBQ_WORKER_CMD` or
`DATABASE_URL` is skipped when it is not set (so milestone 2 can run with nothing but a server), and
the run ends with a summary of what was skipped and which variable would enable it:

```
OK (skipped=4)

jobq conformance: tests were SKIPPED because these variables are not set:
  DATABASE_URL, the Postgres URL for the servers the suite starts itself: needed by 4 tests, e.g. ...
  JOBQ_SERVER_CMD, the command that starts your server, a built binary: needed by 4 tests, e.g. ...
```

A milestone counts as passed only when nothing in it was skipped. Each project's `make conformance`
sets every variable, so nothing is skipped there.

## What the suite does to your programs

- Every test uses queues, workers and keys of its own, so the suite runs against a server that holds
  other data, and leaves its jobs behind (on queues named `t-...`).
- Tests that need a slow or vanished database start your server through a small TCP proxy in front
  of Postgres, which can hold every byte (the database "hangs") or close every connection and refuse
  new ones (it is "gone"). Postgres itself is never touched.
- Shutdown tests send SIGTERM and SIGINT, and one sends SIGSTOP and SIGCONT to a worker, to make it
  lose a lease.
- Timings are short and bounded: a run of all four milestones takes about half a minute, and nothing
  waits longer than the behaviour under test needs.

## When a test fails

Failure messages say what the spec expects, with the request and the response, for example
`claim on t-... returned 4 jobs, want 5 ... A claim must skip rows another claim has locked (FOR
UPDATE SKIP LOCKED), not wait for them`. For the tests that start your programs, the message ends
with the last lines of their stdout and stderr.

## load.py

```sh
python3 load.py --url http://127.0.0.1:18200 --rate 200 --duration 10 --mode cycle
```

It sends operations at a fixed rate from a bounded pool of keep-alive connections and prints
throughput and latency percentiles per endpoint. `--mode enqueue` exercises the write path only;
`--mode cycle` enqueues, claims and completes, so claims contend for rows. Take a CPU profile of the
server while it runs. It refuses more than 1,000 operations a second or two minutes: it is for finding
where the time goes, not for capacity planning.
