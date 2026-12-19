# Architecture

Ascend is one Rust binary that serves a JSON API under `/api` and a React single-page app for everything
else, backed by one PostgreSQL database. The curriculum is Markdown compiled into the binary. The only
external runtime dependency is the Anthropic API, and the app degrades gracefully without it.

```mermaid
flowchart LR
  subgraph Browser
    SPA[React SPA]
    JSW[JS/TS worker]
    PYW[Pyodide worker]
  end
  subgraph Server["ascend-api (one binary)"]
    MW[middleware: request id, trace, timeout, compression, security headers, rate limit, CSRF]
    R[routes]
    CORE[ascend-core services]
    CUR[(curriculum: embedded Markdown)]
    DIST[(embedded web/dist)]
  end
  PG[(PostgreSQL)]
  AN[Anthropic API]
  SPA -- "/api JSON + SSE" --> MW --> R --> CORE
  SPA -- "static assets" --> DIST
  CORE --> PG
  CORE --> CUR
  CORE -- "HTTPS, streaming" --> AN
  SPA --> JSW
  SPA --> PYW
```

## Repository layout

```
crates/core      domain layer: config, errors, entities, content engine, auth, AI, services (no HTTP)
crates/api       HTTP adapter: router, middleware, extractors, routes, static hosting (lib + bin)
crates/grader    server-side grading: learner code in a WebAssembly sandbox (Wasmtime, CPython, QuickJS)
crates/builder   build service: compiles learner Rust and Go to wasm32-wasip1 test binaries (rustc, clippy, go)
migration        SeaORM migrations, append-only
content          curriculum (tracks/modules/lessons) and practice problems, Markdown + YAML
web              React SPA, code runners (Web Workers), visualisation engine
scripts          problem validator, grader runtime fetcher, dev helpers
runtimes         (gitignored) the grader's WebAssembly runtimes (`make grader`) and the builder's toolchain workspace (`make builder`)
capstones        the Go and Rust tracks' capstone, `jobq`: spec, conformance suite, references and starters (below)
docs             this file and architecture decision records
```

`capstones/` holds the project the Go and Rust tracks end in, which learners build on their own machines
rather than in the browser: a specification (`SPEC.md`), a language-neutral conformance suite in Python
(`conformance/`), and a reference and a starter in each language (`go/`, `rust/`), each a standalone
project with its own `go.mod` or `Cargo.toml` and lockfile. None of it is part of the server: it is
outside the Cargo workspace and the lesson manifests, and `.dockerignore` keeps it out of the image.
CI checks it with `capstones/ci.sh` (the "Capstones" job; locally `make capstones`), using the toolchain
versions the projects' own manifests declare, not the builder's pins.

## Request lifecycle

1. **Edge.** Railway terminates TLS and forwards to the container; it sets `X-Real-IP`, which is the only
   client-IP source the rate limiter trusts (`CLIENT_IP_HEADER=x-real-ip`).
2. **Middleware** (outermost first, `crates/api/src/app.rs`): request ID (generated, then propagated to the
   response), tracing span, 240 s timeout, Brotli/gzip compression, security headers (CSP, HSTS, frame
   denial). Under `/api` only: a 512 KiB body limit, a loose per-IP rate limit, and CSRF enforcement.
   Tighter buckets sit on the expensive routes: sign-up and login per IP, password attempts per account,
   and model calls and graded submissions per session, so learners sharing one NAT address do not throttle each other. A 429
   always carries `Retry-After`, and the client's retry policy honours it.
3. **Extractors** resolve the session cookie once per request and cache the user in request extensions
   (`crates/api/src/extractors.rs`). `CurrentUser` rejects with 401; `MaybeUser` never fails.
4. **Routes** are thin: parse input, call one service, map the result. They never touch the database
   directly.
5. **Services** (`crates/core/src/services`, `crates/core/src/auth`, `crates/core/src/ai`) own the logic and
   return `AppResult<T>`. `AppError` is semantic (`NotFound`, `Conflict`, `RateLimited`, `AiDisabled`, …); the
   API maps it to HTTP in exactly one place (`crates/api/src/error.rs`) and never leaks internal details.

## Data

Thirty tables in twenty-four append-only migrations (`migration/src`):

| Area | Tables |
|---|---|
| Identity and security | `users`, `sessions`, `login_devices`, `email_tokens`, `rate_limits` (unlogged), `invites`, `invite_redemptions` |
| Learning | `lesson_progress`, `module_preferences`, `quiz_attempts`, `submissions`, `activity_days`, `review_items`, `practice_reviews`, `track_enrolments` |
| Daily goal | `study_days`, `badges`, `push_subscriptions` |
| Audio | `audio_feeds`, `audio_listens`, `audio_reviews` |
| AI | `conversations`, `messages`, `ai_usage`, `interviews` |
| Community and admin | `comments`, `content_reports`, `admin_audit`, `admin_digest_weeks`, `admin_preferences` |

Everything a user owns cascades on account deletion, except comments, problem reports and admin audit
entries: they keep a null author, so replies keep their context and records stay whole. Progress and preferences use composite primary keys
and single-statement upserts (`INSERT … ON CONFLICT DO UPDATE`), so there is no read-modify-write race.
Invariants live in the schema where they can: a partial unique index allows one active interview per
learner, and `activity_days` has one row per learner per day, which is what streaks are computed from. A
day is the learner's own calendar day in the IANA zone on their account (`users.timezone`, set from the
browser and validated against `pg_timezone_names`); Postgres does the conversion.

The daily goal (`crates/core/src/services/daily.rs`, `GET /api/daily`) sits on top of these. A learner
sets a goal in minutes of active study (`users.daily_minutes`). While a lesson, problem, review, mock interview
or coach page is open, visible and in use, or while audio plays on the listening page (visible or not), the
browser posts a beat once a minute (`web/src/lib/useStudyBeat.ts`); the server
counts at most one minute per 50 seconds into `study_days`, one row per learner per local day, and marks
the day's goal met there. The streak is unchanged in kind: it counts `activity_days` (a completed step), so
time on a page fills the goal but never the streak, and one missed day a week is forgiven
(`services/activity.rs`). Today's plan offers a short text review (up to eight questions on the same Leitner
schedule as the audio review, `review_items`; at most five new questions a day and two from one lesson,
counted in `study_days.introduced`), one new coding problem, the core roadmap's next lesson and the next lesson of
each elective track the learner is enrolled in. A lesson step picks up where the learner stopped: the lesson
page reports the furthest section heading (a level-2 heading) scrolled past, and the server keeps it in
`lesson_progress.read_position` (m0022), moving it only forward (`services/reading.rs`). An advance at least
20 seconds after the one before (or after the lesson was opened) counts as a section read: into
`study_days.sections_read` and, as a completed step, into `activity_days`. The step links to that heading,
estimates the minutes left from the share of the lesson's text after it, and is done for the day once a
section was read or a lesson finished. The overview also gives the pace: the roadmap's remaining hours at
the weekly hours the learner planned (`users.weekly_hours`) and at the hours a week they actually studied
over the last 28 days. Solved problems come back (`services/practice.rs`): every
passing problem submission feeds a second Leitner schedule, `practice_reviews` (m0023), with gaps of 3, 7, 21,
60 and 120 days; a solve before the problem is due changes nothing, and the plan offers one due problem a day to
solve again from the starter code (`/practice/<slug>?again=1`, which leaves the saved draft and attempts alone).
Each enrolled elective also offers an exercise: the first one without a passing attempt in the track's lessons the
learner has opened, else in its next lesson. `review_items.lapses` counts every miss of a review question (quiz,
text review, audio review) from m0023 on, with no backfill (box 1 is no sign of a miss: the audio review puts a
question heard for the first time there), and the plan names up to three lessons whose questions, still in box 3 or lower,
were missed at least twice in all. Badges are awarded
when the overview is read and stored in `badges`. An opt-in reminder goes out from the hourly
maintenance loop at the learner's chosen local hour (`users.reminder_hour`) while their goal is still open,
through every channel they have: email to a confirmed address when Resend is set up, and a push
notification to each device where they turned notifications on when VAPID keys are set. A learner with
neither is not claimed; `users.reminded_on` is claimed before sending so replicas never send twice, and a
failed send is not retried. `study_days` expires with `activity_days` after 400 days.

Push (`crates/core/src/services/push.rs`, the crypto in `crates/core/src/webpush.rs`) is Web Push with
VAPID: the profile page registers the service worker (`web/public/sw.js`, which only shows notifications
and opens the app; no fetch handler, no cache) when a learner turns notifications on, subscribes with the
browser's push service and saves the subscription in `push_subscriptions` (m0024: endpoint, the two
client keys, cascading; at most ten per learner, the least recently reached dropped first). To send, the
server encrypts the message to the device's keys (`aes128gcm`, RFC 8291), signs an ES256 token naming the
push service (RFC 8292) and POSTs it to the endpoint, so the vendor sees that a message went to a device
but not its content. Endpoints come from the client, so only `https` URLs on the known push services'
hosts are accepted when saved and again before each send, redirects are not followed and a send gives up
after eight seconds. A 404 or 410 deletes the subscription; other failures keep it. The cryptography is
pure Rust on RustCrypto (`p256`, `aes-gcm`, `hkdf`). Routes: `GET /api/push/key`,
`GET|POST|DELETE /api/push/subscriptions`, `POST /api/push/test` (ten an hour per account).

Content is **not** in the database. Rows reference content by stable slug (`track/module/lesson`), so
lessons can be edited and redeployed without a migration, and progress survives re-ordering.
Elective tracks (`elective: true` in `track.md`, e.g. a language track) sit outside the roadmap's
phases; `track_enrolments` (m0021, cascading) records the ones a learner joined, and the roadmap
lists every elective with its own next lesson once enrolled (`services/electives.rs`,
`services/roadmap.rs`). A learner's lesson totals (`GET /api/progress`) count the core lessons and those of the
electives they are enrolled in.

## Content engine

`crates/core/src/content` embeds `content/` with `include_dir!`, parses front matter, extracts the special
fenced blocks (`exercise`, `quiz`, `viz`), strips quiz answers from what the client receives, builds a table
of contents, links previous/next lessons, validates every cross-reference and every quiz and exercise block
(unknown keys are errors), fingerprints the corpus for ETags (combined with the build id and SPA shell, so a
deploy that changes a response's shape invalidates cached copies), and builds an in-memory search index. It runs once at boot and again in the Docker build
(`ascend-api --check-content`), so a broken lesson fails the build, not the deploy.

## Authentication

- Passwords follow NIST SP 800-63B-4: at least 15 characters at sign-up, no composition rules, and each new
  password screened against Have I Been Pwned's breach corpus with k-anonymity (only five hex digits of its
  SHA-1 leave the server; the check fails open if the service is down).
- Argon2id password hashing on Tokio's blocking pool; login verifies against a dummy hash for unknown
  emails so timing does not reveal which emails are registered. Password attempts are limited per account,
  or per device for a browser that has signed in to that account before (an `ascend_device` cookie), so
  an attacker's guesses cannot lock the owner out.
- Account recovery: a single-use, one-hour reset link (256-bit token in the URL fragment, stored hashed in
  `email_tokens`, consumed atomically) sets a new password, signs out every session and proves the
  address; sign-up sends a seven-day verification link. Mail goes through Resend's HTTP API; requests
  answer the same way whether or not an account exists.
- Opaque 256-bit session tokens in an `HttpOnly`, `SameSite=Lax`, `Secure` cookie. The database stores only
  the SHA-256 of the token, so a database leak cannot be replayed. Sessions expire after 30 days, or after
  14 days unused; they are revocable individually or all at once, and an hourly task sweeps dead rows.
- CSRF: `SameSite=Lax`, plus an `Origin`/`Referer` check against the configured origin, plus a required
  `X-Requested-With` header that cross-origin pages cannot send without a CORS preflight (which is never
  granted).

See [ADR 0002](adr/0002-server-side-sessions.md).

## Admin

`/admin` in the SPA is a dashboard over `/api/admin` (`crates/api/src/routes/admin.rs`, logic in
`crates/core/src/services/admin.rs`). One extractor, `Operator`, admits either a session whose account has
the `admin` role (read from the database on every request, so a demotion is immediate) or the
`ADMIN_TOKEN` bearer secret, which is how the first admin is made. It shows accounts, progress,
scores, usage, sessions and content engagement, and acts on accounts (role, sign-out everywhere,
password-reset link, deletion), comments and invites. It never returns coach messages or interview
transcripts, and never lists submitted code: `POST /api/admin/submissions/{id}/code` returns one
attempt and audits the opening (a POST so a refetch cannot open it silently). Learners read their
own attempts with `GET /api/submissions/{target}` (the editor's "Your past attempts"; with no draft in
the browser, the editor starts from the latest one). A report on a coding problem stores the reporter's
latest attempt (`content_reports.submission_id`, m0019). Every change is written to `admin_audit` in the same transaction
as the change, with the actor; the log holds account UUIDs but no emails or comment text, and
retention drops it after a year. Guard rails are in the service, not the UI: nobody can remove their
own admin role, and admins cannot be deleted until demoted, so the last admin cannot lock everyone out.

Content is read-only there: it is Markdown compiled into the binary and validated in CI, so it is
changed through the repository. Learners feed it instead: `POST /api/reports` (`services/reports.rs`)
files a problem report against a lesson or problem, and admins resolve or dismiss them (audited, with
the report id but never its text).

The funnel (`services/funnel.rs`) groups accounts by UTC sign-up week and counts onboarding, a first
lesson, a first finished module (the curriculum's lesson→module map is passed to Postgres as two
arrays) and activity in days 8–14 and 22–28; a cohort only counts towards a return week once that week
has ended. It also lists the lesson each learner quiet for 14 days last touched. Registration records
the invite it consumed in `invite_redemptions` (short id and note, not a foreign key, so attribution
survives revoking the invite). The weekly digest (`services/digest.rs`) is sent from the hourly
maintenance loop on Mondays after 16:00 UTC; the week is claimed with an insert into
`admin_digest_weeks` first, which is what makes it once-only across replicas.

## AI features

`crates/core/src/ai` holds a small typed client for the Anthropic Messages API (non-streaming and SSE
streaming, JSON-schema constrained output, adaptive thinking with an effort level, prompt caching on the
system prompt). Three products sit on top:

- **Coach**: the system prompt is ordered stable-first (persona, curriculum map) and volatile-last (the
  current lesson, the learner's code, progress) so repeated turns hit the prompt cache. It is instructed to
  give hints and questions, never full solutions to exercises.
- **Quiz generation**: JSON-schema output, validated again server-side.
- **Mock interviews**: an interviewer persona per round type; in assisted mode a separate pair-programmer
  endpoint is enabled and everything the candidate asks it is recorded in the transcript; the evaluation is a
  JSON-schema rubric with an extra "AI direction and verification" dimension for assisted rounds.

Every model call first places a hold on the day's budget in `ai_usage` (per user per UTC day, under a row
lock): its estimated input plus its `max_tokens` of output, capped at what is left, which also lowers the
call's `max_tokens`. Settling replaces the hold with the tokens actually billed, so no call can overshoot
the limit. Streaming replies run in a spawned task that persists the reply even if
the browser disconnects; the HTTP response is only a consumer of a channel. See
[ADR 0004](adr/0004-llm-cost-controls.md).

## Code execution

Learner code runs twice. The browser runs it for instant feedback: `web/src/runner` runs
JavaScript/TypeScript (TypeScript stripped by Sucrase) and Python (Pyodide) in dedicated Web Workers with
network APIs removed, and enforces wall-clock limits by terminating the worker. For a signed-in learner the
code also goes to `/api/submissions`, and the server grades it itself in a WebAssembly sandbox
(`crates/grader`: CPython and QuickJS compiled to WASI, run by Wasmtime with time, memory, stack and
concurrency limits, and compared with the expected values on the host). Only the server's verdict is
recorded. The harness and the comparison rule are one file each, shared by the browser and the server
(`crates/grader/harness`), and every exercise and problem has reference solutions the server grades in CI
(`solutions/`). In production the grading runs in a separate service (`--serve-grader`) with no secrets.
See [ADR 0003](adr/0003-client-side-code-execution.md), [ADR 0005](adr/0005-server-side-grading.md) and
[ADR 0006](adr/0006-scaling-the-deployment.md).

### Rust and Go

The language tracks' exercises are compiled, not interpreted, and run only on the server
([ADR 0007](adr/0007-compiling-rust-and-go.md)). The learner edits one file; the exercise supplies a test
file, which the editor shows read-only.

```mermaid
sequenceDiagram
  participant B as Browser
  participant A as API (SubmissionService)
  participant U as builder (ascend-builder)
  participant G as grader (in-process, or --serve-grader)
  B->>A: POST /api/submissions {language: rust|go, code}
  A->>A: forbid rules (regex, comments removed)
  A->>U: POST /build {source, tests, lints} (BUILDER_TOKEN)
  U-->>A: diagnostics + wasm32-wasip1 test binary (none if it does not compile)
  A->>G: run_program {wasm, test names, time limit}
  G-->>A: per test: passed, output, ms (one fresh instance each)
  A-->>B: tests + checks (lint, forbid) + diagnostics; stored in submissions
```

1. **Forbid rules** (`forbid` in the exercise) match the learner's file with comments removed.
2. **Build.** `ascend-builder` compiles the learner's file and the test file against prebuilt blessed
   dependencies: Rust with `clippy-driver` then `rustc --test`, Go with `go test -c` plus `go vet` and
   staticcheck. It returns every diagnostic, with positions in the files as submitted, and the binary
   when nothing is an error. No cargo, no network, a 30 s deadline per build.
3. **Run.** The grader validates the module (WASI preview 1 imports only, 32 MiB at most), compiles it
   with Winch and runs each test the loader found in the test file in its own instance, with the
   per-test time limit and the sandbox's memory limit.
4. **Verdict.** Passed when every test passed, the learner's file has no warning (`lint` check) and no
   forbid rule matched (`forbid` check). A compile error fails every test and the lint check.

The API reaches the builder through `BUILDER_URL` and `BUILDER_TOKEN` (production, the `builder`
service), or runs it in-process from a prepared directory, `BUILDER_DIR` (default `runtimes/builder`,
made by `make builder`; how development and CI run). With neither, Rust and Go exercises answer "not
available on this server". The builder service itself reads `BUILDER_TOKEN` (required, 32+ characters),
`BUILDER_DIR` (`/opt/ascend/builder` in its image), `BUILDER_SLOTS` (builds at once; 1 in production),
`BUILDER_TIMEOUT_SECS` (30), `HOST`, `PORT` and `LOG_JSON`. Each reference solution in
`solutions/exercises/<lesson>/<id>.rs|.go` is graded in CI, which also checks that every starter fails.

## Visualisations

`web/src/viz` is a frame-based engine: each algorithm is a pure generator from input to a list of frames
(full state snapshot plus one explanatory sentence), capped at 600 frames. The player scrubs, steps and
plays at variable speed; renderers share one set of primitives and tones. Content embeds a visualisation
with a JSON fence (` ```viz {"type": "graph", "algorithm": "dijkstra", …} `).

## Operations

- **Config** is read once from the environment and validated at boot (`crates/core/src/config.rs`);
  production refuses to start with insecure cookies, with `RESEND_API_KEY` but no `EMAIL_FROM`, or with
  one VAPID key without the other or a pair that does not match.
- **Logs** are JSON in production, one line per request with the request ID.
- **Metrics and traces** (`crates/core/src/metrics.rs`, `crates/api/src/telemetry.rs`) are pushed over
  OTLP when `OTEL_EXPORTER_OTLP_{METRICS,TRACES}_ENDPOINT` are set: request durations by route template
  and status, grading runs and queue wait, AI tokens and budget decisions, rate-limit refusals,
  retention, email, and pool and grading-slot gauges. Every replica labels its data with its
  `RAILWAY_REPLICA_ID`. No label or span carries personal data; only spans are exported, never log events.
  SLOs and alerts: [SLO.md](SLO.md); what to do when one fires: [RUNBOOK.md](RUNBOOK.md).
- **Health**: `/api/healthz` (liveness) and `/api/readyz` (database reachable, AI configured, content
  version, build). Railway gates rollouts on `/api/readyz`. `/api/features` tells the UI which optional
  features (AI, email, audio, push) this deployment has.
- **Migrations** run on boot before the server binds; a failing migration exits non-zero and the previous
  deployment keeps serving.
- **Shutdown** drains in-flight requests on SIGTERM (25 s), then background work (30 s), inside Railway's
  60 s drain window; tested in `crates/api/tests/shutdown.rs`.
- **Maintenance**, hourly on every replica: sweep expired sessions and email links, prune rate-limit state,
  send the weekly admin digest and the daily reminders (email and push) when due, and run the retention round
  (`crates/core/src/services/retention.rs`), which one replica at a time takes through an advisory lock.

## Deployment

`.railway/railway.ts` declares everything ([ADR 0006](adr/0006-scaling-the-deployment.md)). While Ascend is
invite-only it runs lean: `ascend` (one replica, grading in-process), `Postgres` and `builder` (Rust and Go
compilation). Three switches in that file decide the rest; each is one apply (runbook, "Scaling back up"
and "Compiling Rust and Go"):

| Service | What | Replicas | Reached | Switch |
|---|---|---|---|---|
| `ascend` | API and SPA (this binary) | 1, or 2+ with `PHASE_2` | public domain | always |
| `Postgres` | primary, 50 GB volume | 1 | private network | always |
| `builder` | `ops/builder/Dockerfile`: Rust and Go toolchains, compiles learners' code to wasm; a token, no other secrets | 1+, one build at a time each | private network | `LANGUAGES` |
| `grader` | same image, `--serve-grader`: the WebAssembly runtimes and a token, no other secrets | 2+ | private network | `PHASE_2` |
| `prometheus` | OTLP metrics receiver, SLO rules, 30 days on a volume | 1 | private network | `OBSERVABILITY` |
| `alertmanager` | routes alerts to `ALERT_WEBHOOK_URL` | 1 | private network | `OBSERVABILITY` |
| `jaeger` | traces (in memory) | 1 | private network | `OBSERVABILITY` |
| `grafana` | provisioned dashboards over the three above | 1 | public domain, sign-in | `OBSERVABILITY` |

Idle cost is memory held, billed every minute. Three settings keep it small. `TOKIO_WORKER_THREADS=2` and
`MALLOC_ARENA_MAX=2` matter because Railway reports its 24-vCPU limit as the CPU count. The grader also maps
runtimes that were compiled ahead of time (`python.cwasm`, `qjs.cwasm`, written by `--prepare-grader` in the
image build) instead of compiling them into anonymous memory at boot. Measured idle RSS: 470 MB by default,
342 MB with the two variables, 97 MB with all three.

## Scaling notes

Replicas share everything that matters through Postgres: sessions, budgets and the security rate limits
(sign-up, login, password attempts, model calls and graded submissions, as GCRA state in an `UNLOGGED`
table updated by one conditional upsert), and the retention round's advisory lock. Only the loose general
bucket is per replica, which is fine for what it guards.

- **API replicas** scale with request CPU. Each holds `DATABASE_POOL_MAX` (15) connections and a rolling
  deploy briefly doubles them, so Postgres's 100 connections support about four replicas; boot warns when
  headroom drops below 10. Past that, put PgBouncer (transaction mode) in front for the app and keep a
  direct connection for migrations: their advisory lock is transaction-scoped but held open for the
  whole run, pinning a server connection, and long DDL should not queue behind app traffic.
- **Grader replicas** scale with grading CPU, independently: 2 runs each, and the API retries a busy
  replica once. `GraderSaturated` says when to add one.
- **Builder replicas** scale with Rust and Go submissions. Each runs one build at a time (0.1 to 0.4 s;
  `BUILDER_SLOTS=1` until each job has its own uid, ADR 0007) and answers 503 with `Retry-After` when
  its queue wait runs out, so add replicas rather than slots.
- **Postgres** is the next bottleneck: the hot read paths (curriculum, lessons, problems) never touch it,
  and retention bounds the tables that grow per attempt and per message.
