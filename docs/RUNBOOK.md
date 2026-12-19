# Runbook

What to do when an alert fires or a deploy misbehaves. Each alert in
`ops/prometheus/rules.yml` links to a section here. Objectives are in
[SLO.md](SLO.md); the deployment is in `.railway/railway.ts`.

## Scaling back up

Production runs lean while Ascend is invite-only: one `ascend` replica grading in-process, plus `Postgres`
and the `builder` that compiles Rust and Go (`LANGUAGES`; see [Compiling Rust and Go](#compiling-rust-and-go)).
The rest of this runbook (alerts, Grafana, Jaeger, the grading service) applies once the switches in
`.railway/railway.ts` are on:

1. `OBSERVABILITY = true`, then `railway config plan` and `railway config apply`. This recreates
   Prometheus (its `prometheus-data` volume was kept), Alertmanager, Jaeger and Grafana. Then set
   `GF_SECURITY_ADMIN_PASSWORD` and `ALERT_WEBHOOK_URL` again ("Secrets" below), register
   `grafana.ascend.engineering` again ("Domains"), and add its CNAME and TXT records back at Cloudflare.
2. `PHASE_2 = true`, then plan and apply. This creates the `grader` service and gives the API two
   replicas that grade through it. Set the grader's `GRADER_TOKEN` again before the API needs it.

Check the plan before applying: it should only add.

## Secrets

Secrets live only in Railway variables (`preserve()` in `railway.ts` keeps
them out of the repository). Set or rotate with the CLI, which redeploys the
service:

```bash
railway variables --service grader --set "GRADER_TOKEN=$(openssl rand -hex 32)"   # the API references it
railway variables --service builder --set "BUILDER_TOKEN=$(openssl rand -hex 32)" # the API references it
railway variables --service grafana --set "GF_SECURITY_ADMIN_PASSWORD=$(openssl rand -base64 24)"
railway variables --service ascend --set "RESEND_API_KEY=re_..." --set "EMAIL_FROM=Ascend <noreply@your-domain>"
railway variables --service alertmanager --set "ALERT_WEBHOOK_URL=https://discord.com/api/webhooks/..."
```

Rotating `GRADER_TOKEN` redeploys the grader first; the API picks up the
reference on its next deploy, so redeploy the API right after
(`railway redeploy --service ascend`). Between the two, grading answers 503.

`BUILDER_TOKEN` works the same way. Set it before the builder's first deploy: without it the service
exits at start-up and crash-loops. After rotating it, redeploy the API; until then Rust and Go
submissions fail (the builder refuses the old token) and everything else works.

## Post-deploy check

`.github/workflows/post-deploy.yml` runs `web/e2e/postdeploy.spec.ts` against production after every
deploy (on the "success" deployment status Railway's GitHub app posts), daily at 08:23 UTC, and from the
Actions tab. Signed out it checks `/api/features` (compiled exercises and audio on), the main pages and
the first lesson of every track at 1360 and 390 px (no browser errors, no 5xx, no horizontal scroll),
and that Rust and Go exercises ask for a sign-in. Signed in, with the smoke account, it enrols in both
language tracks if needed, runs a Rust and a Go exercise (the starter must fail, the reference solution
from the checked-out commit must pass), checks that `/api/audio`, `/api/audio/review`, `/api/daily`,
`/api/roadmap` and `/api/progress` answer 200, and that an episode's play link leads to a file the bucket
serves (a ranged GET answers 206). Run it yourself with
`cd web && POSTDEPLOY=1 BASE_URL=https://ascend.engineering npx playwright test e2e/postdeploy.spec.ts --project=desktop`
(add `SMOKE_EMAIL` and `SMOKE_PASSWORD` for the signed-in part).

A failure opens an issue titled "Production post-deploy check failing", assigned to the owner (or comments
on the open one), and the next passing run closes it. The run says which failure it is:

- *Production never served <commit>*: Railway reported the deployment live, but 20 minutes later
  `/api/readyz` still names another build. Nothing was checked. Look at the service's deployments.
- *A post-deploy check failed*: production serves the commit and a check failed. The step log names the
  check; the `post-deploy-report` artifact has screenshots (traces are off: they would hold the password).
- A warning *Production is behind main*: main's head has not reached production. Usually it is waiting
  for approval in Railway (next section).

**The smoke account** is an ordinary account used only by this check: invite it ("Invites" below),
register with a generated password, then set the repository secrets `SMOKE_EMAIL` and `SMOKE_PASSWORD`
(`gh secret set SMOKE_PASSWORD`). The check completes onboarding and enrolment itself if needed and signs
out at the end. Without the secrets (forks, local runs) the signed-in part is skipped with a warning.

**Every Actions run on a commit gates its deploy.** Railway's "Wait for CI" holds a deployment until every
GitHub Actions run on the commit has finished, and a failed run skips it. Scheduled runs (this check, the
nightly crawl, the daily dependency audit in `audit.yml`, `ci-dispatch.yml`) belong to main's head, so one that fails while the head waits for CI or
approval makes Railway skip it. Deploy it with "Deploy Latest Commit" (`CMD + K` on the service) once the
failure is understood.

## Dependabot merges

`dependabot-automerge.yml` turns on GitHub's auto-merge for minor and patch updates; GitHub merges a few
seconds after the required checks pass, as the workflow token (`github-actions[bot]`). A push made with
that token starts no workflow, so no CI runs on main for it. `ci-dispatch.yml` closes that gap: after a
Dependabot pull request's CI succeeds, and hourly, it dispatches CI on main if main's head has no run.

Railway still does not deploy those commits by itself. Their deployments wait as `NEEDS_APPROVAL` with
`approvalReason: EXTERNAL_CONTRIBUTOR` (`railway deployment list --service ascend --json`): Railway does
not deploy a push from a GitHub user without a linked Railway account until someone approves it, and
`github-actions[bot]` cannot have one. A CI run does not approve anything. Once approved, "Wait for CI"
applies: Railway waits for every GitHub Actions run on the commit, the dispatched CI included (Railway
documents no difference between trigger events), and deploys if none failed. To ship them, approve the
newest such deployment in the service's Deployments tab (older ones are superseded), or let the next push
by a person deploy main's head, which includes them.

**Push notifications** (the daily reminder on learners' devices) need a VAPID key pair. Generate one
with the binary and set both variables; the subject is how a push service can reach us (it defaults to
`PUBLIC_ORIGIN`):

```bash
cargo run -q -p ascend-api -- --generate-vapid-keys   # prints VAPID_PUBLIC_KEY=... and VAPID_PRIVATE_KEY=...
railway variables --service ascend --set "VAPID_PUBLIC_KEY=B..." --set "VAPID_PRIVATE_KEY=..."
railway variables --service ascend --set "VAPID_SUBJECT=mailto:ops@your-domain"                  # optional
```

The API refuses to start with one key and not the other, or with a pair that does not match. Without
them, `/api/features` reports `push: false` and the profile says notifications are not set up. Changing
the pair invalidates every subscription: push services refuse messages signed with a new key, so
learners must turn notifications on again on each device. Rotate only if the private key leaks.

## API errors

`ApiErrorBudgetFastBurn` / `SlowBurn`.

1. Grafana, "Ascend overview": which routes carry the 5xx (requests by status
   class, then by route)? Was there a deploy at the start (`service_version`
   label on the series)?
2. A deploy: roll back by redeploying the previous deployment in Railway. The
   schema allows it (`migrate::Plan::SchemaAhead`: an older build starts
   against a newer schema without migrating).
3. Not a deploy: `railway logs --service ascend` filtered to `level":"ERROR"`;
   the request id in a log line finds its trace in Jaeger.
4. Database errors: see [database connections](#database-connections) and
   check Postgres in Railway (CPU, disk, connections).

## Latency

`ApiSlow`. Check the latency panel by route, then database pool use (a
saturated pool queues every request) and CPU per replica in Railway. Adding
API replicas helps CPU-bound slowness; it does not help a slow query (find it
from a trace's spans) or an exhausted Postgres.

## Grading

`GradingSlow`, `GraderSaturated`, or learners seeing "every code runner is
busy".

1. Slots busy (dashboard, "Queue wait p95 and slots busy") and graded runs by
   outcome: a wave of `time_limit` means learners' infinite loops, which hold
   a slot for their whole budget.
2. Add capacity: raise the `grader` replica count in `.railway/railway.ts`,
   `railway config plan`, then `railway config apply`. Each replica runs
   `GRADER_SLOTS` (2) at once; prefer replicas to slots.
3. The API retries a busy replica once; persistent 503s from `/api/submissions`
   mean every replica is full or the grader is down (`railway logs --service grader`).

## Compiling Rust and Go

The `builder` service compiles learners' Rust and Go into WebAssembly test binaries; the API (or the
grader) runs them ([ADR 0007](adr/0007-compiling-rust-and-go.md)). It holds no secrets but
`BUILDER_TOKEN` and has no public domain.

**Symptoms and what to check.**

- *"Not available on this server"* for every Rust and Go exercise: the API has no builder. Check that
  `LANGUAGES` is on in `.railway/railway.ts` and that the `ascend` service has `BUILDER_URL` and
  `BUILDER_TOKEN` (`railway variables --service ascend`). Python and JavaScript are unaffected.
- *Busy* (a 503 with `Retry-After` from `/api/submissions`, for Rust and Go only): every builder slot
  stayed taken for the queue timeout. Look at `railway logs --service builder` (one `built` line per
  build, with `elapsed_ms` and slots `in_use`/`total`) and CPU in Railway. Add replicas (below).
- *Builds timing out* (a compile error saying the build ran out of time): each build has 30 s
  (`BUILDER_TIMEOUT_SECS`), after which its processes are killed. A normal build takes 0.1 to 0.4 s,
  so a timeout means a starved CPU (check the replica's CPU and memory in Railway) or one pathological
  submission (compile-time evaluation or macro expansion that never ends), which only fails itself.
- *Builds failing for everyone* (an error 500, or every submission reporting a build failure):
  `railway logs --service builder` for `build failed` or `builder workspace not found`. The workspace
  is baked into the image, so the latter means a broken image: redeploy the previous deployment.
- *The builder crash-loops right after a deploy*: its log says `BUILDER_TOKEN is required` (or that it
  must be at least 32 characters). Set it ("Secrets" above), then redeploy the API.

**Scaling.** Raise the `builder` replica count in `.railway/railway.ts`, plan and apply. Keep
`BUILDER_SLOTS` at 1: compilers of every job run as one user, so two overlapping builds could read each
other's in-flight source through `/proc` (`include_str!`). Builds are short, so a replica handles a few
per second; slots go above 1 only once each job runs as its own uid (or under `hidepid` or Landlock).

**Saving cost.** `LANGUAGES = false` removes the service and the API's two variables in one apply; Rust
and Go exercises then say they are not available. Turning it back on needs `BUILDER_TOKEN` set again.

**Bumping the learner toolchain.** Learners' Rust and Go are compiled with the versions in
`crates/builder/toolchain/rust-version` and `go-version`; the image, CI's checks of everything learners
see, and `make builder` all read them. To move to a new release:

1. Edit `rust-version` (or `go-version`, and `go-version.sha256` with the checksum from
   <https://go.dev/dl/> for `go<version>.linux-amd64.tar.gz`). For Rust, install it locally:
   `rustup toolchain install <version> --profile minimal -c clippy -c rustfmt -t wasm32-wasip1`.
2. `make builder` (it prepares with the pinned versions and warns if it cannot find them), then re-grade
   every solution: `cargo run -q -p ascend-api -- --grade-solutions rust/` and `go/`. Expect lint
   changes: a new clippy lint can fail a reference solution or flag a starter, and a changed message
   breaks lesson text that quotes it. Fix the solutions, starters and lessons, not the lint list.
3. `python3 scripts/check_code_blocks.py --require` and `python3 scripts/check_program_exercises.py
   --require` (lesson code and formatting on the new version), then `make image-builder`: its build
   fails if the image's `rustc -V` or Go is not the pinned version.
4. Open a PR. CI repeats all of this with the new versions (its caches are keyed on them); the image
   job builds the builder and compiles a Rust and a Go exercise through it.

The repository's own code follows `stable` in CI and the Rust of the root `Dockerfile`, independently.
The capstones (`capstones/`) follow neither: CI checks them with the versions their own `go.mod` (`go`
line) and `Cargo.toml` (`rust-version`) declare, so bumping the pins does not move them.

**First deploy** (the change that adds the builder):

1. Merge to main. CI builds both images and compiles a Rust and a Go exercise through the builder.
2. `railway config plan`. It should only add: `Create service builder`, and set `BUILDER_URL` and
   `BUILDER_TOKEN` on `ascend` (1 to add, 2 to change, 0 to destroy). Stop if it changes anything else.
3. `railway config apply`. The new builder has no token yet, so it fails to start until the next step;
   the API's deploy from this apply may not pass its health check either, and the running deployment
   keeps serving. Both are expected.
4. Set the token: `railway variables --service builder --set "BUILDER_TOKEN=$(openssl rand -hex 32)"`.
   This deploys the builder; wait until `/healthz` passes (`railway logs --service builder` shows
   `build service listening`).
5. Redeploy the API so it resolves the reference: `railway redeploy --service ascend`.
6. Verify with one submission: open a Rust or Go exercise signed in, submit the starter, and see the
   server's results (tests and the lint check) rather than "not available".

## Database connections

`DbPoolNearlyExhausted`, or boot logs "connection budget nearly exhausted".
Every API replica holds up to `DATABASE_POOL_MAX` (15) connections, and a
rolling deploy briefly doubles the replicas. Postgres allows 100. Lower the
pool, remove replicas, or put a pooler (PgBouncer in transaction mode) in
front of Postgres; migrations need a direct connection because they take a
session-level advisory lock.

## Telemetry

`NoTelemetry`: check the `prometheus` service is up and has disk (volume
alert), then an API replica's logs for `telemetry export disabled` or OTLP
errors. The app keeps serving without telemetry; only visibility is lost.

## Email

Password reset or verification emails not arriving: `ascend_emails_total{outcome="failed"}`
on the dashboard, then `railway logs --service ascend` for "email failed";
the provider's error is logged, not shown to learners. Without
`RESEND_API_KEY` production reports email as unavailable and the UI hides it.

## Audio

The API's four `AUDIO_S3_*` variables are references to the `audio` bucket's credentials
(`.railway/railway.ts`), so regenerating the credentials in the bucket's Credentials tab redeploys the
API with the new ones. Until they were references they were copies, and a regenerated secret left
`/api/audio` answering 503 (the bucket refusing the signed manifest request with 403) until someone
noticed. If that happens again, someone has set the variables by hand: `railway config plan` then shows
them changing back to `audio.*`; apply it.

## Backups

Railway backs up the Postgres volume on the schedules set on the volume itself
(Postgres service, Backups tab). `.railway/railway.ts` does not set them, so check
there after recreating the database. Turn on daily and weekly backups.

To restore, pick a backup in the Backups tab and restore it. Railway stages the
restore as a change that takes the service down briefly. Review it before
deploying. Afterwards, check `/api/readyz` and sign in.

## Prometheus storage

Metrics live on the `prometheus-data` volume, which `.railway/railway.ts` mounts at `/prometheus`
(`volumeMounts: { "/prometheus": promData }`: mount path to volume). The config engine silently ignores
any other shape, so check after recreating the service:

    railway volume list                      # "Attached to: N/A" means it is not mounted
    railway volume --service <prometheus service id> attach --volume prometheus-data --yes
    railway volume --service <prometheus service id> update --volume prometheus-data --mount-path /prometheus

If `railway config plan` ever proposes setting a volume attachment to null, it is about to detach
it; stop and fix the file (`railway config pull --json` shows the shapes the engine reads).

The service runs with `RAILWAY_RUN_UID=0`, because the volume is owned by root and the image runs as
`nobody`. If Prometheus logs `fs_type=OVERLAYFS_SUPER_MAGIC` at start-up, the volume is not mounted,
and metrics are lost on every deploy.

## Domains

`ascend.engineering` is registered at Cloudflare, which also hosts its DNS. The app is served at
`https://ascend.engineering` and Grafana at `https://grafana.ascend.engineering`. `www` and the Railway
domain answer with a 308 to the apex (`REDIRECT_HOSTS`), because the CSRF check accepts only
`PUBLIC_ORIGIN`.

Each host needs two records at Cloudflare. The first is a CNAME to the target that Railway shows
(`railway domain status <host> --service <svc>`). The second is the TXT record
`_railway-verify[.<sub>]`. Keep the CNAMEs **DNS only** (grey cloud). If they are proxied, requests
reach Railway from Cloudflare addresses, so `X-Real-IP` and every per-IP rate limit see Cloudflare
instead of the learner.

To add a host: run `railway domain <host> --service <svc>` (custom domains cannot be registered from
`railway.ts`), add both records, then list the host in that service's `domains` in `railway.ts`.

## Admin

The admin dashboard is at `/admin` (a shield icon in the header) for accounts with the `admin` role:
users and their progress, a sign-up funnel, content usage, problem reports, comment moderation,
invites (with the accounts each created), AI usage and an audit log of every admin change. It deliberately does not show coach
conversations or interview transcripts. Submitted code is never listed: "View code" on a user's page opens one attempt, and each
opening is audited (the privacy page says so). Open it only to answer the learner or check a report.

The production image has no shell, so make the first admin with the operator token:

    T=$(railway variables --service ascend --json | jq -r .ADMIN_TOKEN)
    curl -s -X PUT https://ascend.engineering/api/admin/roles -H "Authorization: Bearer $T" \
      -H "x-requested-with: fetch" -H "content-type: application/json" \
      -d '{"email": "you@example.com", "role": "admin"}'

The role applies on the next request; no need to sign in again. From then on, admins promote and
demote each other from a user's page. Nobody can remove their own admin role or delete their own
account there, and an admin's account cannot be deleted until the role is removed. Locally,
`ascend-api --set-role EMAIL admin|user` does the same with a database connection.

**Locked-out learners.** "Send password reset link" on a user's page needs email. Without it (or when
the learner never gets the email), "Copy a password reset link" gives you the link to pass on yourself:
it works once, for an hour, replaces any earlier reset link, and the audit log records that you took it.
Unlike an emailed link, using it does not mark the address as confirmed.

**Problem reports.** Learners report mistakes, broken pieces and unclear explanations from the foot of
each lesson and problem (10 an hour, 25 open at most per learner). Work the queue at `/admin/reports`:
fix the content in the repo, deploy, then mark the report resolved (or dismiss it). A report on a coding
problem carries the reporter's latest attempt at it; "View code" on the card opens it (audited). Closed
reports are deleted a year after closing.

**Weekly email.** Every Monday at 16:00 UTC the hourly maintenance loop emails each admin a summary of
the previous week (sign-ups, activity, AI use, new reports, where learners went quiet). It needs email
(`RESEND_API_KEY`, `EMAIL_FROM`); without it nothing is sent and the overview page says so. Each week is
claimed in `admin_digest_weeks` before sending, so replicas and restarts never send twice; if every
send fails the claim is released and the next hour retries. To resend a week, delete its row. Admins
turn it off for themselves on the overview page, which also previews it.

## Invites

Sign-up is invite-only in production (`SIGNUPS=invite` in `.railway/railway.ts`). Existing accounts
are unaffected. Admins manage invites at `/admin/invites`. Without a session, use the operator API
with `ADMIN_TOKEN`, a Railway secret:

    T=$(railway variables --service ascend --json | jq -r .ADMIN_TOKEN)
    A=https://ascend.engineering/api/admin/invites
    H=(-H "Authorization: Bearer $T" -H "x-requested-with: fetch" -H "content-type: application/json")
    curl -s "${H[@]}" -X POST $A -d '{"note": "Sam"}'                        # 1 use, no expiry
    curl -s "${H[@]}" -X POST $A -d '{"uses": 20, "days": 14, "note": "meetup"}'
    curl -s "${H[@]}" $A                                                     # list: id, uses, note
    curl -s "${H[@]}" -X DELETE $A/<id>                                      # revoke

(Those lines are bash or zsh. In fish, put the headers inline.) Creating an invite returns a `link`,
`https://ascend.engineering/register?invite=<code>`. The default is one sign-up with no expiry. The
code is shown once, because only its hash is stored. Unknown, used-up, expired and revoked codes all
get the same refusal. A sign-up that fails (for example, the email is taken) does not spend a use.

With a database connection, `ascend-api --create-invite [--uses N] [--days D] [--note TEXT]`,
`--list-invites` and `--revoke-invite <id>` do the same.

To rotate the token, run `railway variables --service ascend --set "ADMIN_TOKEN=$(openssl rand -hex 32)"`.
Without `ADMIN_TOKEN`, bearer requests to `/api/admin` answer 404; the dashboard still works for
admins with a session.

To run the end-to-end suites against production, create an invite with several uses and one day,
pass the code as `E2E_INVITE`, and revoke the invite afterwards.

To open sign-up again, set `SIGNUPS: "open"` and apply.
