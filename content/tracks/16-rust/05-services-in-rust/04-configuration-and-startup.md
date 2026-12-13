---
slug: configuration-and-startup
title: "Configuration and start-up: typed config, secrets, boot order, health and graceful shutdown"
description: Load a Rust service's configuration once into real types that fail at boot with the variable's name, keep secrets out of logs and error messages, start in a deliberate order, answer liveness and readiness honestly, and shut down inside the platform's kill window, reading this app's own main.rs, config.rs and serve.rs.
minutes: 60
difficulty: medium
tags: [rust, configuration, secrets, startup, health-checks, graceful-shutdown, tokio, languages]
---
Configuration in a Python service usually lives in two places at once. There is a `settings.py` that reads the environment when it is imported, and there are the `os.environ.get` calls that someone added later, deep in a view, for a feature flag or a timeout:

```python
# settings.py: runs when the module is first imported
DATABASE_URL = os.environ["DATABASE_URL"]
PAYMENTS_API_KEY = os.environ.get("PAYMENTS_API_KEY", "")

# payments/views.py
def charge(request):
    timeout = int(os.environ.get("PAYMENTS_TIMEOUT_SECS", "5"))
    ...
```

Ported to Rust in the first month, both habits survive. This is the whole service:

```rust
use axum::Router;
use axum::routing::post;

#[derive(Debug)]
struct Config {
    database_url: String,
    payments_api_key: String,
    port: String,
}

fn load_config() -> Config {
    Config {
        database_url: std::env::var("DATABASE_URL").unwrap(),
        payments_api_key: std::env::var("PAYMENTS_API_KEY").unwrap_or_default(),
        port: std::env::var("PORT").unwrap_or("8080".to_string()),
    }
}

async fn charge() -> String {
    // Read where it is used, like os.environ.get in a Django view.
    let timeout_secs: u64 = std::env::var("PAYMENTS_TIMEOUT_SECS")
        .unwrap_or("5".to_string())
        .parse()
        .unwrap_or(5);
    format!("charged (payment timeout {timeout_secs}s)\n")
}

async fn refund() -> String {
    let limit: u64 = std::env::var("REFUND_LIMIT_CENTS")
        .unwrap()
        .parse()
        .unwrap();
    format!("refunded up to {limit} cents\n")
}

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt().without_time().init();
    let config = load_config();
    tracing::info!("starting with {config:?}");
    let app = Router::new()
        .route("/charge", post(charge))
        .route("/refund", post(refund));
    let addr = format!("127.0.0.1:{}", config.port);
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
```

Started with `PAYMENTS_TIMEOUT_SECS=30s` (an operator's typo) and without `REFUND_LIMIT_CENTS`, then sent three requests with `curl`:

```text
charged (payment timeout 5s)
curl: (52) Empty reply from server
charged (payment timeout 5s)
```

and the service's own output:

```text
 INFO habit: starting with Config { database_url: "postgres://app:hunter2@db:5432/app", payments_api_key: "sk_live_51HxQ2vKd8", port: "47101" }

thread 'tokio-rt-worker' (2981850) panicked at examples/habit.rs:30:10:
called `Result::unwrap()` on an `Err` value: NotPresent
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

A reviewer leaves five comments.

1. **The first log line ships two credentials to the log store.** `#[derive(Debug)]` on a struct of `String`s prints every field, and the database password and the live payments key are now in every log index, backup and support export that holds that line.
2. **`30s` became 5 seconds, silently.** `.parse().unwrap_or(5)` treats "malformed" as "unset". The operator believes the timeout is 30 seconds, and nothing will ever say otherwise.
3. **A missing variable is found by the first customer who asks for a refund.** The process started, took traffic, and the refund route panicked on a request (the connection dropped with no response; Tokio caught the panic in that connection's task, so the next `charge` worked). The fault was knowable at boot.
4. **`port: String`.** `PORT=80800` is accepted by `load_config` and fails later, inside `bind`, with an error that does not name the variable.
5. **Configuration is read in three places**: `load_config`, `charge` and `refund`. Nobody can list what this service needs without reading every handler, and a test cannot set it without mutating the process environment, which every other test shares.

This lesson builds the alternative and then follows the process through its life: a configuration loaded once, a boot order chosen on purpose, health endpoints that mean something, and a shutdown that finishes before the platform's `SIGKILL`. The worked example is this app's backend (`crates/api/src/main.rs` and its neighbours). Handlers, state and middleware belong to [axum and tower](/learn/rust/services-in-rust/axum-and-tower); pools and migrations to [databases with sqlx and SeaORM](/learn/rust/services-in-rust/databases-with-sqlx-and-seaorm).

## The idiom: one `Config`, parsed once, from a lookup you can replace

```rust
/// A variable's value; empty or blank counts as unset.
fn get(lookup: &impl Fn(&str) -> Option<String>, name: &'static str) -> Option<String> {
    lookup(name).filter(|v| !v.trim().is_empty())
}

/// Optional, but must parse when present. Never use it for a secret:
/// the error quotes the value.
fn parse<T>(
    lookup: &impl Fn(&str) -> Option<String>,
    name: &'static str,
) -> Result<Option<T>, ConfigError>
where
    T: FromStr,
    T::Err: Display,
{
    get(lookup, name)
        .map(|raw| {
            raw.trim().parse::<T>().map_err(|e| ConfigError::Invalid {
                name,
                reason: format!("{raw:?}: {e}"),
            })
        })
        .transpose()
}

impl Config {
    pub fn from_env() -> Result<Config, ConfigError> {
        Config::from_lookup(|name| std::env::var(name).ok())
    }
```

```rust
let env = parse(&lookup, "APP_ENV")?.unwrap_or(Environment::Development);
let host = parse(&lookup, "HOST")?.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
let port = parse(&lookup, "PORT")?.unwrap_or(8080);
```

```rust
let grader = match (
    parse::<Uri>(&lookup, "GRADER_URL")?,
    get(&lookup, "GRADER_TOKEN"),
) {
    (Some(url), Some(token)) => Some(GraderConfig {
        url,
        token: SecretString::from(token),
    }),
    (None, None) => None,
    (Some(_), None) => {
        return Err(ConfigError::Invalid {
            name: "GRADER_TOKEN",
            reason: "required with GRADER_URL".into(),
        });
    }
    (None, Some(_)) => {
        return Err(ConfigError::Invalid {
            name: "GRADER_URL",
            reason: "GRADER_TOKEN is set but GRADER_URL is not".into(),
        });
    }
};
```

The struct it fills holds real types, not strings:

```rust
#[derive(Debug)]
pub struct Config {
    pub env: Environment,
    pub bind_addr: SocketAddr,
    pub database_url: SecretString,
    pub pool_max: NonZeroU32,
    pub request_timeout: Duration,
    pub grader: Option<GraderConfig>,
}
```

Run over five environments, each with a valid `DATABASE_URL` plus the variables shown in the program (the whole file is in `solutions/examples`):

```text
configuration error: PORT: "80800": number too large to fit in target type
configuration error: APP_ENV: "prodution": expected development or production
configuration error: REQUEST_TIMEOUT_SECS: "30s": invalid digit found in string
configuration error: GRADER_TOKEN: required with GRADER_URL
Config {
    env: Development,
    bind_addr: 127.0.0.1:8080,
    database_url: SecretBox<str>([REDACTED]),
    pool_max: 10,
    request_timeout: 30s,
    grader: Some(
        GraderConfig {
            url: http://grader.internal:8080/,
            token: SecretBox<str>([REDACTED]),
        },
    ),
}
```

Every piece is a decision a reviewer can check:

- **The lookup is a parameter.** `from_lookup` is a pure function from "how to read a variable" to `Result<Config, ConfigError>`; `from_env` is its one-line production adapter. Tests pass a `HashMap` and never touch the process environment, which matters more in Rust than in Python: `std::env::set_var` is `unsafe` in the 2024 edition, because another thread may be reading the environment, and `cargo test` runs tests on many threads.
- **Parse, don't validate.** Each value is parsed into the type the code will use: `SocketAddr`, `Duration`, `NonZeroU32`, an `Environment` enum, an `http::Uri`. After `from_lookup` returns, no code anywhere parses configuration again, so no request can fail on it. This is [make illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable) applied to the process's inputs.
- **"Optional but valid when present" is `Result<Option<T>, E>`**, the shape [errors as values](/learn/rust/errors-and-types/errors-as-values) derives with `transpose`. The default is applied to the `Option` after `?` has dealt with the error, so "absent" and "malformed" can never be confused again.
- **The error names the variable and quotes what it got.** An operator reading `PORT: "80800": number too large` at 3 a.m. knows which variable to fix without opening the code.
- **Blank means unset.** Dashboards and IaC tools often set a variable to the empty string instead of deleting it. One `filter` in `get` makes that rule uniform instead of a surprise in one field.
- **Pairs that only make sense together are one `Option`.** `Option<GraderConfig>` with both fields inside cannot represent "a URL without a token". The four-arm `match` is the only place that has to think about the bad combinations, and the compiler checks it covers them.
- **Cross-field rules live in the loader.** `production` without a grader is refused at boot, not discovered when the first learner submits code.

## This app's loader, read like a reviewer

`crates/core/src/config.rs` opens with the rule this lesson argues for: configuration is loaded once from the environment and validated eagerly, so a misconfigured deploy fails at boot with a clear message rather than at the first request that touches the value. Its helper for numbers and booleans is the `parse` above in a different shape:

```rust repo:crates/core/src/config.rs
fn parse_or<T: std::str::FromStr>(name: &'static str, default: T) -> Result<T, ConfigError>
where
    T::Err: std::fmt::Display,
{
    match std::env::var(name) {
        Ok(raw) => raw.parse::<T>().map_err(|e| ConfigError::Invalid { name, reason: e.to_string() }),
        Err(_) => Ok(default),
    }
}
```

and its `validate` holds the cross-field rules, among them the pairing the loader above enforces with its four-arm `match`:

```rust repo:crates/core/src/config.rs
if self.grader_url.is_some() && self.grader_token.is_none() {
    return Err(ConfigError::Invalid { name: "GRADER_TOKEN", reason: "required with GRADER_URL".into() });
}
```

Production refuses to start with insecure cookies, with `RESEND_API_KEY` but no `EMAIL_FROM`, or with an `ADMIN_TOKEN` shorter than 32 characters. Tests build `Config` as a plain struct literal (`crates/api/tests/api.rs` has a `config(url)` function that does exactly that), which is the payoff of a configuration that is data rather than a global.

Four things a reviewer would still push on, each found by reading the file against the rules above:

| In the code | The push |
|---|---|
| `"production" \| "prod" => Environment::Production, _ => Environment::Development` | A typo (`APP_ENV=prodution`) silently becomes development, which in this app turns the production checks off, makes a grader that fails to load a warning instead of fatal, switches `LOG_JSON` off, so logs are text the log explorer cannot parse, and, if the email key is also missing, uses `Mailer::Log`, which writes password-reset emails, links included, to the log. Parse into the enum and reject anything else |
| `bind_addr: String` built with `format!("{host}:{port}")` | `HOST=0.0.0.0.0` passes `from_env`, and the process connects to Postgres, runs migrations and loads the curriculum before `bind` rejects it with an error that does not name `HOST`. A `SocketAddr` field fails in the loader |
| `GRADER_SLOTS` parsed as `usize`; `BUILDER_SLOTS` filtered with `*n > 0` | Zero is rejected for one pool of workers and accepted for the other. `NonZeroUsize` says it in the type |
| `parse_or::<u32>("DATABASE_POOL_MAX", 20)?.max(2)` | A value of 0 or 1 is corrected without a word. A silent correction is a silent default with extra steps: refuse it, or log that it happened |

The grading service, the same binary run as `--serve-grader`, does not use `Config` at all. It reads its few variables in `run()`, and one of them is the opening habit exactly:

```rust repo:crates/api/src/grading_service.rs
if let Some(slots) = env("GRADER_SLOTS").and_then(|s| s.parse().ok()) {
    options.slots = slots;
}
```

`GRADER_SLOTS=two` is ignored and the default used. Even a three-variable role deserves the same `parse` helper.

## Hand-written, or a crate

The standard library gives you `std::env::var` and `FromStr`, and for a service whose configuration is environment variables only, that is often all you need: the loader above is about 60 lines, has no dependencies, and its error messages are yours. The crates earn their place when the sources multiply:

| Crate | What its documentation says it is | Reach for it when |
|---|---|---|
| `envy` 0.4 | Deserialises environment variables into a `serde` struct; field names map to variable names, with an optional prefix | You want the struct to be the schema and have fewer than a dozen flat variables. Cross-field rules are still yours |
| `figment` 0.10 | Combines providers (`Env`, `Toml`, `Serialized` defaults) with `merge` (override) and `join` (fill gaps), and reports which source a bad value came from | Defaults, a file and the environment must layer, and you want errors that say "in `app.toml`" or "from `APP_`-prefixed env" |
| `config` 0.15 | Layered, hierarchical configuration from defaults, files in several formats, the environment and overrides; can watch files | The same layering, older and more widely deployed; pick one of the two per organisation |
| `clap` 4 | Command-line parsing; with its `env` feature, an argument can fall back to an environment variable (`#[arg(env)]`) | The binary has real flags. This app's `main.rs` parses `--grade-solutions`, `--set-role` and friends by hand from `std::env::args()`, which is the point where `clap` with subcommands would pay |

Whatever builds it, the output is one typed struct, built before anything else runs and passed down explicitly, in axum inside the application state.

## Secrets: out of `Debug`, out of errors, out of the repository

A secret leaks through four doors: `Debug` output, error messages, the repository and comparisons that take longer the more of the secret you guessed. This app shuts each one.

**`Debug`.** `secrecy::SecretString` (0.10.3, this app's version) wraps the value so that `Debug` prints `SecretBox<str>([REDACTED])`, as the output above shows, and the struct holding it can derive `Debug` without thinking. The crate's documentation states its goals: limit accidental exposure through channels like debug logging, wipe the value from memory on drop (through `zeroize`), and make every access explicit through the `ExposeSecret` trait. With the `serde` feature, a secret can be deserialised but not serialised, so it cannot leave through `serde` either. In review, `expose_secret()` is the line to read: it should appear where the value goes over the wire or into a client constructor, and nowhere near a `format!`. `grep -n expose_secret` lists every place this app touches a secret; `connect_db` in `state.rs` is one of them.

**Error messages.** The value of a secret must never reach a `reason` string, which is why the `parse` helper's comment says not to use it for one: it quotes the raw value. Library errors are a subtler door: their messages were written for whoever debugs the library, and some quote their inputs. This app scrubs its database connection error before it goes anywhere, and the comment says why:

```rust repo:crates/api/src/state.rs
// A connect error can quote the URL it failed to use, password included;
// it goes to logs, so strip the credentials first.
Database::connect(opts)
    .await
    .map_err(|e| anyhow::anyhow!("database connect: {}", redact_credentials(&e.to_string())))
```

A unit test beside `redact_credentials` pins that guarantee.

**The repository.** The Twelve-Factor App's chapter on config (Adam Wiggins, 2011, [III. Config](https://12factor.net/config)) gives the test: could the codebase be open-sourced at any moment without compromising any credentials? This repository is public; `.railway/railway.ts` declares every variable but marks the secrets `preserve()`, so their values live only in the platform (`docs/RUNBOOK.md`, "Secrets").

**Timing.** Comparing a presented token with `==` stops at the first byte that differs, so the time it takes depends on how much of the prefix was right, and an attacker who can measure it learns the secret a byte at a time. The grading service compares this way instead:

```rust repo:crates/api/src/grading_service.rs
fn authorised(service: &Service, headers: &HeaderMap) -> bool {
    let Some(given) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    let given: [u8; 32] = Sha256::digest(given.as_bytes()).into();
    // Constant time over equal-length digests.
    given.iter().zip(service.token_hash.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}
```

Two ideas are combined. Hashing both sides first means the comparison is always 32 bytes against 32 bytes, so neither the length of the real token nor a matching prefix of it changes how much work is done (a matching prefix of the input produces an unrelated digest). The fold then touches every byte: `a ^ b` is zero only where the bytes are equal, `acc | …` accumulates any difference, and nothing returns early. The caveat is the compiler, which may turn such a pattern back into a branch; the `subtle` crate, which calls itself "best-effort", hides the value from the optimiser with a volatile read. For new code, `subtle::ConstantTimeEq` says what you mean:

```rust
use subtle::ConstantTimeEq;

/// Both are SHA-256 digests, so the lengths always match.
pub fn same_digest(given: &[u8; 32], expected: &[u8; 32]) -> bool {
    given.ct_eq(expected).into()
}
```

### `.env` is for your laptop, and it walks up the tree

`dotenvy` reads a `.env` file into the process environment. Its documentation for `dotenv()` says two things a reviewer needs: it loads the file "from the current directory or parents", and variables that already exist in the environment are preserved. The second makes it safe-ish in production, where the platform sets everything; the first is the trap. Here is a binary started from a release directory, with a forgotten development `.env` two levels up (scratch path shortened to `…`):

```rust
fn main() {
    match dotenvy::dotenv() {
        Ok(path) => println!("loaded {}", path.display()),
        Err(e) => println!("no .env file: {e}"),
    }
    for name in ["DATABASE_URL", "APP_ENV"] {
        println!("{name} = {:?}", std::env::var(name).ok());
    }
}
```

```text
$ cd …/srv/app/releases/v42 && APP_ENV=production ./server
loaded …/srv/.env
DATABASE_URL = Some("postgres://dev:dev@localhost:5432/app_dev")
APP_ENV = Some("production")
```

`APP_ENV` came from the real environment; `DATABASE_URL`, which the deploy forgot, came from a file nobody knew the process could see. This app calls `dotenvy::dotenv().ok();` unconditionally at the top of `main`. In its distroless image there is no `.env` anywhere, so it is harmless there; on a shared host or a CI runner it is not. The conservative shape is to load `.env` only when `APP_ENV` is unset or `development`, or only in debug builds (`#[cfg(debug_assertions)]`), and to name the file explicitly with `dotenvy::from_filename` so the walk cannot happen.

## Start-up order is a design

`main.rs` states its most important ordering decision in its first comment:

```rust repo:crates/api/src/main.rs
//! Boot order matters: migrations run before the server binds so a healthy
//! `/readyz` means "schema is current". If migrations fail the process exits
//! non-zero and the platform keeps the previous deployment serving. See
//! `migrate.rs` for the advisory lock and the rollback case.
```

The whole sequence, as `main` runs it:

| Step | What runs | If it fails | Why here |
|---|---|---|---|
| 1 | `dotenvy::dotenv()`, `Config::from_env()` | Exit 1 with the variable's name on stderr | Nothing else can run without it, and the log format itself is configuration (`LOG_JSON`) |
| 2 | `telemetry::init(config.log_json, …)` | Never: an exporter that cannot be built is a warning | Every later step logs; this is why step 1's error is plain text, not JSON |
| 3 | `connect_db`, then `check_connection_budget` | Exit 1; the budget check only warns | Replicas × `DATABASE_POOL_MAX` against Postgres's `max_connections`, logged at boot where an operator sees it |
| 4 | `migrate::run` under a Postgres advisory lock | Exit 1 | Before `bind`, so the old deployment keeps serving if it fails, and "ready" implies "schema current" |
| 5 | Load the curriculum | Exit 1 | A broken lesson must not reach a replica that answers health checks |
| 6 | `load_grader`, `load_builder` (`spawn_blocking`) | Depends on the environment: the next section | A second or two of CPU to compile runtimes, off the async workers |
| 7 | `AppState::build`, `password::warm_up()` | Exit 1 on a client that cannot be built | `warm_up` computes the dummy Argon2 hash now, so the first login for an unknown email is not slower than the rest, which would reveal that the address is unknown |
| 8 | Metric gauges, router, the hourly maintenance task | | Needs the state |
| 9 | `TcpListener::bind`, then `serve` | Exit 1 | Last: from here on the platform may send traffic |

The migration step is the subtle one. Two replicas booting together would both see migration N pending and race; `migrate.rs` takes `pg_advisory_xact_lock` first, so the second replica waits and finds nothing to do. And because a rollback redeploys an older binary against a newer schema, the plan has four outcomes rather than two:

```rust repo:crates/api/src/migrate.rs
match (unknown.is_empty(), pending.is_empty()) {
    (true, true) => Plan::UpToDate,
    (true, false) => Plan::Apply(pending),
    (false, true) => Plan::SchemaAhead(unknown),
    (false, false) => Plan::Diverged { unknown, pending },
}
```

`SchemaAhead` boots (every migration here is expand-then-contract, so old code runs on the new schema); `Diverged` refuses. The [data and migrations](/learn/case-study-ascend/the-system/data-and-migrations) case study covers the expand/contract discipline that makes the first one safe, and [build and deploy](/learn/case-study-ascend/shipping/build-and-deploy) follows the same boot order from the platform's side.

### Fail fast or degrade

Each dependency gets one of three answers at boot: refuse to start, start without the feature and say so, or start and retry in the background. This app's grader shows the first two side by side:

```rust repo:crates/api/src/state.rs
match tokio::task::spawn_blocking(move || ascend_grader::Grader::load(&dir, options)).await? {
    Ok(grader) => {
        tracing::info!(dir = %config.grader_dir.display(), slots, "grader ready");
        Ok(Some(GradingBackend::Local(grader)))
    }
    Err(e) if config.is_production() => Err(anyhow::anyhow!("grader: {e}")),
    Err(e) => {
        tracing::warn!(error = %e, "grader unavailable: attempts cannot be recorded until `make grader`");
        Ok(None)
    }
}
```

The rule behind it: **refuse to start when the service cannot do its core job correctly; degrade when a feature can be switched off cleanly and the client told.** A production replica without a grader would accept submissions it cannot record, so it must not boot, and the previous deployment keeps serving. The Rust and Go builder is never fatal, because those exercises can answer "not available on this server" and nothing else depends on them; a missing AI key disables the coach the same way. `/api/features` tells the frontend what to hide, so "degraded" is a designed state rather than a pile of 500s.

The third answer, start and retry, belongs to dependencies that come and go at run time. Postgres is one of them after boot: the pool reconnects on its own, which is why the boot-time connection is a test that the configuration is right, not a promise that the database will stay up.

## Health: liveness and readiness answer different questions

```rust repo:crates/api/src/routes/health.rs
/// Liveness: the process is up.
async fn healthz() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

/// Readiness: dependencies are reachable. Railway health checks hit this.
async fn readyz(State(state): State<AppState>) -> (StatusCode, Json<serde_json::Value>) {
    let db_ok =
        state.db.execute_raw(Statement::from_string(sea_orm::DatabaseBackend::Postgres, "SELECT 1")).await.is_ok();
    let status = if db_ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
```

Kubernetes' page "Liveness, Readiness, and Startup Probes" gives the vocabulary every platform borrows. A failing **liveness** probe makes the kubelet restart the container; it exists to catch a process that is running but cannot make progress, such as a deadlock. A failing **readiness** probe removes the pod from its Services' endpoints without restarting anything. A **startup** probe holds the other two off until a slow boot has finished. The same page warns that a badly implemented liveness probe causes cascading failures: restarts under high load push more work onto the remaining pods.

Three design rules fall out:

- **Liveness checks only the process.** `healthz` returns a constant. If it queried Postgres, a database blip would restart every replica at once, and restarts do not fix a database.
- **Readiness checks what this replica needs to serve correctly, and nothing optional.** `readyz` fails only on the database. It *reports* whether AI is configured but does not fail on it, because a replica without the coach is still worth sending traffic to.
- **Slow boots need a startup allowance, not a lenient liveness probe.** This app's boot includes migrations and compiling grader runtimes; `railway.ts` gives it `healthcheckTimeout: 120` seconds.

Know what your platform does with the probe. Railway's documentation ("Healthchecks") says the healthcheck is called only at the start of a deployment, to decide whether to route traffic to it, and is not used for continuous monitoring. Here `/api/readyz` therefore gates rollouts: because migrations ran before `bind`, the first 200 proves the schema is current and Postgres reachable, and a deployment that never answers 200 never receives traffic. On Kubernetes the same endpoint would be probed every few seconds for the pod's whole life, and the trade-off changes: a readiness check on a shared database marks *every* pod unready during an outage, leaving the load balancer nothing to route to, where serving 503s with a useful body might have been better. Teams split on this; the defensible middle is to check the shared dependency with a generous failure threshold, so a blip does not empty the pool.

## Graceful shutdown inside the kill window

A deploy replaces the process. The platform sends `SIGTERM`, waits, then sends `SIGKILL`, which cannot be caught. Kubernetes waits 30 seconds by default ("Termination of Pods": a TERM to the main process of each container, then KILL when the grace period expires). Railway's default, from its deployments reference, is **0 seconds** unless `RAILWAY_DEPLOYMENT_DRAINING_SECONDS` is set, so a service that never sets it has no graceful shutdown at all, however carefully the code is written. This app sets it:

```typescript repo:.railway/railway.ts
// Time between SIGTERM and SIGKILL for a replaced deployment. The
// server's own shutdown is bounded to fit inside it: 25 s for open
// connections, then 30 s for replies still being persisted.
RAILWAY_DEPLOYMENT_DRAINING_SECONDS: "60",
```

### `SIGTERM` and PID 1

In a container whose entrypoint is your binary, as in this app's distroless image (`ENTRYPOINT ["/usr/local/bin/ascend-api"]`, no shell, no init), your process is PID 1 of its PID namespace, and the kernel treats PID 1 specially: a signal from outside the namespace is delivered only if the process has installed a handler for it (`SIGKILL` and `SIGSTOP` excepted). The default action, "terminate", does not apply. The same program run both ways on this machine (Linux under WSL2, `unshare -Urpf` for the namespace; the program sleeps 10 seconds and is sent `SIGTERM` after half a second):

```text
== as an ordinary process
pid 2919922 (handler: false)
exit status 143
== as PID 1 in its own PID namespace
pid 1 (handler: false)
still running after 10.0s
exit status 0 (9.49 s after SIGTERM)
== as an ordinary process --handle-sigterm
pid 2921420 (handler: true)
SIGTERM after 496.8ms: draining, then exiting 0
exit status 0
== as PID 1 in its own PID namespace --handle-sigterm
pid 1 (handler: true)
SIGTERM after 502.6ms: draining, then exiting 0
exit status 0 (.003 s after SIGTERM)
```

Without a handler, PID 1 ignored `SIGTERM`; on a platform it runs until `SIGKILL`, so every deploy waits out the whole window and then cuts every open connection. `tokio::signal::unix::signal`'s documentation adds that the underlying handler, once registered, is never unregistered (a second Ctrl-C does nothing unless your code listens again) and that signals may be coalesced. And `shutdown_signal()` registers its handlers when `serve` first polls it, so during this app's boot steps a `SIGTERM` to PID 1 is ignored too.

### Two stages, two deadlines

What `axum::serve(…).with_graceful_shutdown(signal)` does is short to state, and its documentation (axum 0.8.9) says little beyond "prepares a server to handle graceful shutdown when the provided future completes". The behaviour, which this app's tests in `crates/api/tests/shutdown.rs` pin down over real sockets: when `signal` completes, the server stops accepting, idle keep-alive connections close at once, and every in-flight response runs to completion; the future resolves only after that. It has no deadline. A client that stalled halfway through a streamed response holds it open for ever. This app wraps it:

```rust repo:crates/api/src/serve.rs
let (draining_tx, mut draining) = tokio::sync::watch::channel(false);
let server = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
    .with_graceful_shutdown(async move {
        shutdown.await;
        let _ = draining_tx.send(true);
    });
let deadline = async move {
    if draining.wait_for(|started| *started).await.is_ok() {
        tokio::time::sleep(drain_timeout).await;
    } else {
        std::future::pending::<()>().await;
    }
};
tokio::select! {
    result = server.into_future() => result.map(|()| Drain::Clean),
    () = deadline => Ok(Drain::TimedOut),
}
```

The `watch` channel starts the drain clock at the signal, not at boot, and `select!` drops whichever future loses: if the deadline wins, the server future and every connection task it owns are dropped, which is cancellation, as the [tasks and cancellation](/learn/rust/concurrency-and-async/tasks-cancellation-and-structured-concurrency) lesson explains.

Then `main` runs the second stage:

```rust repo:crates/api/src/main.rs
if serve::serve(listener, app, serve::shutdown_signal(), DRAIN_TIMEOUT).await? == serve::Drain::TimedOut {
    tracing::warn!("connections still open after the drain timeout; shutting down anyway");
}
// Connections are drained; now let in-flight AI replies finish persisting
// (bounded, so a hung upstream cannot block the deploy).
if !serve::finish_tasks(&state.tasks, TASK_TIMEOUT).await {
    tracing::warn!(remaining = state.tasks.len(), "background tasks still running at shutdown");
}
telemetry.shutdown();
```

The background tasks are AI replies streamed to the browser and persisted when they end. The coach handler starts each one with `state.tasks.spawn(…)` on a `tokio_util::task::TaskTracker`, because the reply must be saved even if the browser has gone. That explains the order of the stages: requests still in flight during the drain can start new tasks, so the tracker is closed only once the drain is over. `TaskTracker::close` lets `wait` complete once the set is empty, and does not stop new spawns; `wait` resolves when the tracker is both closed and empty.

A program with the same two stages and short deadlines (3 s drain, 4 s for tasks) shows the order. One request started a 5-second background task, one is a stream that stalls after its first chunk, one takes a second; `SIGTERM` arrives at 0.9 s:

```text
 0.00s  listening
accepted
 0.90s  SIGTERM: listener closed, draining connections
curl: (7) Failed to connect to localhost port 47102 after 0 ms: Couldn't connect to server
new connection: curl exit 7
 1.71s  /slow: responding
 3.91s  drain: deadline passed, abandoning open connections
 5.51s  background task: reply persisted
 5.51s  tasks: all finished
 5.51s  exiting 0
server exit status 0
slow client got: slow done
stream client got: tick
```

| Time | Event | Stage |
|---|---|---|
| 0.90 s | `SIGTERM`; the listener closes, a new connection is refused | 1 starts; drain deadline 3.90 s |
| 1.71 s | `/slow` finishes its response normally | 1 |
| 3.91 s | The stalled stream is still open; the deadline wins the `select!` | 1 ends, `TimedOut` |
| 5.51 s | The background task, started at 0.5 s, persists its reply | 2; deadline 7.91 s |
| 5.51 s | Tracker closed and empty; process exits 0 | done |

Without the `select!` deadline, the same program was still running eight seconds after `SIGTERM`, held by the stalled stream, and exited only to the script's `SIGKILL`, with status 137.

Now this app's arithmetic. 25 s of drain plus 30 s of tasks is 55 s, inside the 60 s window with 5 s to spare. Then `telemetry.shutdown()` flushes traces and then metrics, each with `shutdown_with_timeout(Duration::from_secs(5))`. In the worst case, both stages time out and both exporters hang: 25 + 30 + 5 + 5 = 65 s, and `SIGKILL` arrives during the metrics flush. It only matters when the observability stack is on and something is already wrong, which is when the last spans are most wanted. A reviewer would ask for the flushes to be budgeted inside the window (25 + 20 + 10 = 55 s), or for one deadline computed at the signal and passed to each stage.

Not everything is tracked. The hourly maintenance loop in `main` is a plain `tokio::spawn`, dropped at whatever `.await` it is parked on when the runtime shuts down; that is acceptable because each step is a database transaction that rolls back if abandoned. Work that is not safe to cut belongs in the tracker, or in a `JoinSet` the shutdown path drains:

| | `TaskTracker` (tokio-util) | `JoinSet` (tokio) |
|---|---|---|
| Spawning | `&self`; the tracker is `Clone`, share it in the state | `&mut self`; one owner |
| Results | Not collected; finished tasks free their memory at once | `join_next` returns each output and panics as `JoinError` |
| Dropped | Tasks keep running | Every task is aborted |
| Waiting | `close()`, then `wait()` | Loop on `join_next`; `shutdown()` aborts the rest and waits for them |
| Use it for | Fire-and-forget work started from many handlers | A fixed group with one owner, such as workers started in `main` |

## The process as a whole

**Exit statuses** are how the platform learns what happened, and each has a cause you can recognise in a deploy log:

| Status | Cause | Measured here |
|---|---|---|
| 0 | `main` returned `Ok` | Every graceful run above |
| 1 | `main` returned `Err`; the standard library prints `Error: ` and the error's `Debug` | `PORT=80800` below |
| 101 | A panic in the main thread | The [errors as values](/learn/rust/errors-and-types/errors-as-values) lesson's opening program |
| 143 | `SIGTERM` with no handler (128 + 15) | The ordinary process above |
| 137 | `SIGKILL` (128 + 9): the window ran out, or the OOM killer | The run without a drain deadline |

```rust
use anyhow::Context;

fn main() -> anyhow::Result<()> {
    let port: u16 = std::env::var("PORT")
        .unwrap_or_else(|_| "8080".to_string())
        .parse()
        .context("PORT should be a TCP port number")?;
    println!("binding to port {port}");
    Ok(())
}
```

```text
Error: PORT should be a TCP port number

Caused by:
    number too large to fit in target type
exit status 1
```

The [`anyhow` lesson](/learn/rust/errors-and-types/application-errors-with-anyhow) covers `main` returning a report and when to return `ExitCode` instead. For a service, the rule is that configuration and boot failures return `Err` from `main` (status 1, a message naming the cause), and panics stay reserved for bugs. A 137 in a deploy log after a clean start means the shutdown did not fit its window.

**`#[tokio::main]` and the number of workers.** The macro builds a multi-threaded runtime whose worker count, per `tokio::runtime::Builder::worker_threads` (Tokio 1.54.2), defaults to the number of cores reported by `std::thread::available_parallelism`, and can be overridden with the `TOKIO_WORKER_THREADS` environment variable. On Linux, `available_parallelism` honours the CPU affinity mask and cgroup quotas; on this machine (32 threads), a `systemd-run` scope with `CPUQuota=200%` and `taskset -c 0,1` both made it report 2. The trap is a quota that is real but large. This app's comment says what Railway does:

```typescript repo:.railway/railway.ts
// Railway reports its 24-vCPU limit as the CPU count, so by default the
// runtime starts 24 worker threads and glibc up to 8 malloc arenas per
// core, memory that is billed whether or not anything runs on it. Two
// workers carry far more traffic than Ascend has.
const sized = { TOKIO_WORKER_THREADS: "2", MALLOC_ARENA_MAX: "2" };
```

The runtime's own threads are cheap. An idle `#[tokio::main]` program that ran 256 small tasks measured 33 threads and 4.4 to 4.7 MB resident with the default 32 workers, against 3 threads and 3.4 MB with `TOKIO_WORKER_THREADS=2` (three runs each, release build, rustc 1.98.1, Tokio 1.54.2, Ryzen 9 9950X3D under WSL2). The large cost is what each thread drags in: glibc's per-thread malloc arenas fill with a real workload's allocations. `docs/ARCHITECTURE.md` records this app's idle resident memory at 470 MB by default and 342 MB with the two variables. Set the worker count from the CPU you pay for and the concurrency you need, not from what the platform reports.

## What the community settled on, and where it still argues

Settled: configuration is read once at boot into a typed struct and passed down explicitly; invalid configuration stops the process with a message naming the variable; secrets are wrapped and never logged; the binary handles `SIGTERM` and drains; liveness checks the process, readiness what serving needs.

Still argued:

- **Environment variables for secrets.** They are inherited by child processes and readable through `/proc/<pid>/environ` by the same user. This app met the problem in its own code: loading the in-process builder marks the process non-dumpable on Linux, because learner code compiled there could otherwise read `/proc/self/environ` with `include_str!` (`state.rs`, `load_builder`'s comment). The alternative is secrets as files (Kubernetes secret volumes, the `_FILE` suffix convention some images use) or fetched from a secret manager at boot. Environment variables are fine for a service that runs nothing else; a service that runs untrusted code, or spawns processes, should not hold its secrets there.
- **Readiness and shared dependencies**, above: check the database, or only the process.
- **Fail fast or start degraded.** Fail fast keeps the previous deployment serving and makes the problem loud; degrading keeps a fleet up through a dependency's outage. Both are right for different dependencies, and the decision belongs in code review, per dependency, written down as this app's `load_grader` comment does.

This course's position: hand-write `from_lookup` until you need a second source, parse into real types, reject unknown enum values, keep pairs together in one `Option`, wrap every secret, and fit shutdown inside the platform's window with deadlines you have added up.

## When to break the rule

- **Values that must change without a deploy** (log levels, feature flags, rate limits) do not belong in the boot-time `Config`. Keep them in a `tokio::sync::watch` channel or an atomic swap that a reload path updates, and validate the new value with the same parser before swapping it in.
- **A command-line tool** reads flags first and the environment second: `clap` with `#[arg(env)]` is the idiom, and failing late (when a subcommand needs a value) is acceptable when most subcommands do not.
- **Development conveniences**: a `.env` file, a default `DATABASE_URL` pointing at `localhost`, pretty logs. Keep them, and make each one impossible in production, as this app's production checks do for cookies.

## How it fails in production

**Symptom: every deploy produces a burst of 502s or connection resets, and the old replicas exit with status 137.** Diagnosis: the process never handled `SIGTERM` (PID 1 ignores it without a handler), or the platform's drain time is 0, which is Railway's default, so in-flight requests are cut by `SIGKILL`. Fix: a `tokio::signal` handler wired to `with_graceful_shutdown`, a drain deadline shorter than the platform's window, and the window itself set (`RAILWAY_DEPLOYMENT_DRAINING_SECONDS`, `terminationGracePeriodSeconds`). This app shipped the second half of the bug: its drain code was written and tested, and never ran in production until the window was set, as the build and deploy case study records.

**Symptom: a new deployment hangs in "deploying" and then fails, while the old one keeps serving; the logs show the database refusing connections.** Diagnosis: during the overlap of a rolling deploy, old and new replicas each open a full pool, and replicas × pool size exceeded Postgres's `max_connections`. Fix: size the pool from the budget, as `railway.ts` does in its comment (up to 4 replicas during an overlap × 15 = 60 of 100), and check it at boot, as `check_connection_budget` does.

**Symptom: after an incident review, someone finds that production ran for a week with development behaviour: pretty logs, insecure defaults, a warning where an error was expected.** Diagnosis: the environment variable that selects production was misspelt or missing, and the loader mapped anything unknown to development. Fix: parse into an enum and reject unknown values; make production the variable you must set explicitly, and log the environment in the first boot line (this app's `booting ascend-api` line includes `env`).

**Symptom: a replica's memory is several times its siblings' on a bigger machine, with no extra traffic.** Diagnosis: the runtime sized itself from the CPU count the platform reports, and per-thread allocator arenas filled. Fix: `TOKIO_WORKER_THREADS` (or `#[tokio::main(worker_threads = N)]`) and `MALLOC_ARENA_MAX`, measured against the real workload.

## What a reviewer flags

- **`std::env::var` outside the configuration module.** Read every variable in one place, at boot.
- **`.parse().unwrap_or(default)` or `.ok()` on a configuration value.** Malformed is an error that names the variable, never the default.
- **`_ => Development` (or any catch-all) when parsing an environment name.** Reject unknown values.
- **`String` fields for addresses, durations, URLs and enums.** Parse into the type the code uses.
- **`#[derive(Debug)]` on a struct with a plain `String` secret**, or a secret quoted in an error. Wrap it in `SecretString`; read every `expose_secret()` call.
- **`==` on a token.** Compare digests in constant time.
- **`dotenvy::dotenv()` with no guard**, in a binary that runs in production.
- **`with_graceful_shutdown` with no deadline, background work spawned with no owner, or stage deadlines that do not add up** to less than the platform's window.
- **A liveness probe that checks a dependency.**

## Exercises

```exercise
id: config-fails-at-boot
title: "Fix it: a configuration that fails at boot, with the variable's name"
prompt: |
  `from_lookup` builds the service's configuration from a lookup function (`std::env::var(name).ok()`
  in production, a map in the tests). It is the opening habit in a single function: malformed
  numbers fall back to defaults, a misspelt `APP_ENV` becomes development, a blank `ADMIN_TOKEN`
  counts as a token, `GRADER_URL` without `GRADER_TOKEN` quietly disables the grader, the error for
  a short admin token quotes the token, and the grader's token is a plain `String` that `Debug`
  prints.

  Make it load the configuration the way this lesson does:

  - a malformed value is `ConfigError::Invalid` naming the variable (`PORT`, `REQUEST_TIMEOUT_SECS`,
    `APP_ENV`); only `development` and `production` are environments;
  - an empty or blank value counts as unset;
  - `GRADER_URL` and `GRADER_TOKEN` come as a pair: one without the other is `Invalid`, naming the
    one that is missing;
  - no secret appears in an error message or in `Config`'s `Debug` output.

  Leave `Secret` as it is, and keep the public types' names and fields (you may change a field's
  type to `Secret`). Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::fmt;
    use std::time::Duration;

    /// A secret value. Its `Debug` never shows the value; `expose` is the only
    /// way to read it. Leave it as it is.
    pub struct Secret(String);

    impl Secret {
        pub fn new(value: String) -> Secret {
            Secret(value)
        }

        pub fn expose(&self) -> &str {
            &self.0
        }
    }

    impl fmt::Debug for Secret {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("Secret([REDACTED])")
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Environment {
        Development,
        Production,
    }

    #[derive(Debug)]
    pub struct Grader {
        pub url: String,
        pub token: String,
    }

    #[derive(Debug)]
    pub struct Config {
        pub env: Environment,
        pub port: u16,
        pub request_timeout: Duration,
        pub database_url: Secret,
        pub admin_token: Option<Secret>,
        pub grader: Option<Grader>,
    }

    #[derive(Debug, PartialEq, Eq, thiserror::Error)]
    pub enum ConfigError {
        #[error("{0} is required")]
        Missing(&'static str),
        #[error("invalid {name}: {reason}")]
        Invalid { name: &'static str, reason: String },
    }

    /// Builds the configuration from `lookup`, which returns a variable's value
    /// (`std::env::var(name).ok()` in production, a map in tests).
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
        let env = match lookup("APP_ENV").as_deref() {
            Some("production") => Environment::Production,
            _ => Environment::Development,
        };
        let port = lookup("PORT").and_then(|v| v.parse().ok()).unwrap_or(8080);
        let timeout_secs = lookup("REQUEST_TIMEOUT_SECS")
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);
        let database_url = lookup("DATABASE_URL")
            .map(Secret::new)
            .ok_or(ConfigError::Missing("DATABASE_URL"))?;

        let admin_token = lookup("ADMIN_TOKEN");
        if let Some(token) = &admin_token
            && token.len() < 32
        {
            return Err(ConfigError::Invalid {
                name: "ADMIN_TOKEN",
                reason: format!("{token:?} is shorter than 32 characters"),
            });
        }

        let grader = match (lookup("GRADER_URL"), lookup("GRADER_TOKEN")) {
            (Some(url), Some(token)) => Some(Grader { url, token }),
            _ => None,
        };

        Ok(Config {
            env,
            port,
            request_timeout: Duration::from_secs(timeout_secs),
            database_url,
            admin_token: admin_token.map(Secret::new),
            grader,
        })
    }
test_file:
  rust: |
    use std::collections::HashMap;
    use std::time::Duration;

    use exercise::*;

    const DB: (&str, &str) = ("DATABASE_URL", "postgres://app:hunter2@db:5432/app");
    const GRADER_TOKEN: &str = "gt_5d0c8e1f7a2b4c6d9e0f1a2b3c4d5e6f";

    /// Runs `from_lookup` over exactly these variables.
    fn load(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        from_lookup(|name| map.get(name).cloned())
    }

    fn invalid_name(result: Result<Config, ConfigError>) -> Option<&'static str> {
        match result {
            Err(ConfigError::Invalid { name, .. }) => Some(name),
            _ => None,
        }
    }

    #[test]
    fn a_minimal_environment_gets_the_documented_defaults() {
        let config = load(&[DB]).expect("DATABASE_URL alone should be enough");
        assert_eq!(config.env, Environment::Development);
        assert_eq!(config.port, 8080);
        assert_eq!(config.request_timeout, Duration::from_secs(30));
        assert!(
            config.admin_token.is_none(),
            "admin_token: {:?}",
            config.admin_token
        );
        assert!(config.grader.is_none(), "grader: {:?}", config.grader);
    }

    #[test]
    fn a_missing_database_url_is_reported_by_name() {
        let err = load(&[]).expect_err("there is no default database");
        assert_eq!(err, ConfigError::Missing("DATABASE_URL"));
    }

    #[test]
    fn a_malformed_number_is_an_error_naming_the_variable() {
        let port = load(&[DB, ("PORT", "80800")]);
        assert_eq!(
            invalid_name(port),
            Some("PORT"),
            "PORT=80800 should fail at boot"
        );
        let timeout = load(&[DB, ("REQUEST_TIMEOUT_SECS", "30s")]);
        assert_eq!(
            invalid_name(timeout),
            Some("REQUEST_TIMEOUT_SECS"),
            "REQUEST_TIMEOUT_SECS=30s should fail at boot, not become the default"
        );
    }

    #[test]
    fn a_misspelt_app_env_is_an_error_not_development() {
        let result = load(&[DB, ("APP_ENV", "prodution")]);
        assert_eq!(
            invalid_name(result),
            Some("APP_ENV"),
            "a typo in APP_ENV must not silently turn production checks off"
        );
        let config = load(&[DB, ("APP_ENV", "production")]).expect("production is valid");
        assert_eq!(config.env, Environment::Production);
    }

    #[test]
    fn blank_values_count_as_unset() {
        let config = load(&[DB, ("PORT", ""), ("ADMIN_TOKEN", "  "), ("GRADER_URL", "")])
            .expect("blank values should fall back to their defaults");
        assert_eq!(config.port, 8080);
        assert!(
            config.admin_token.is_none(),
            "a blank ADMIN_TOKEN should mean no token, got {:?}",
            config.admin_token
        );
        assert!(config.grader.is_none(), "grader: {:?}", config.grader);
    }

    #[test]
    fn a_grader_url_without_its_token_refuses_to_start() {
        let result = load(&[DB, ("GRADER_URL", "http://grader.internal:8080")]);
        assert_eq!(
            invalid_name(result),
            Some("GRADER_TOKEN"),
            "GRADER_URL without GRADER_TOKEN should be a configuration error"
        );
        let config = load(&[
            DB,
            ("GRADER_URL", "http://grader.internal:8080"),
            ("GRADER_TOKEN", GRADER_TOKEN),
        ])
        .expect("URL and token together are valid");
        let grader = config.grader.expect("the grader should be configured");
        assert_eq!(grader.url, "http://grader.internal:8080");
    }

    #[test]
    fn a_short_admin_token_is_rejected_without_quoting_it() {
        let err = load(&[DB, ("ADMIN_TOKEN", "letmein-42")]).expect_err("10 characters is too short");
        let message = err.to_string();
        assert!(
            message.contains("ADMIN_TOKEN"),
            "name the variable: {message:?}"
        );
        assert!(
            !message.contains("letmein-42"),
            "the error message quotes the secret: {message:?}"
        );
    }

    #[test]
    fn secrets_never_appear_in_debug_output() {
        let admin = "adm_0123456789abcdef0123456789abcdef";
        let config = load(&[
            DB,
            ("ADMIN_TOKEN", admin),
            ("GRADER_URL", "http://grader.internal:8080"),
            ("GRADER_TOKEN", GRADER_TOKEN),
        ])
        .expect("a valid configuration");
        let shown = format!("{config:?}");
        for secret in ["hunter2", admin, GRADER_TOKEN] {
            assert!(
                !shown.contains(secret),
                "Debug output shows a secret ({secret}): {shown}"
            );
        }
    }
hints:
  - "Write two helpers first: `get(&lookup, name)`, which treats a blank value as `None`, and `parse::<T>(&lookup, name) -> Result<Option<T>, ConfigError>`, which maps a parse failure to `Invalid` naming the variable. Then each field is one line: `parse(&lookup, \"PORT\")?.unwrap_or(8080)`."
  - "Implement `FromStr` for `Environment` so `parse` can read `APP_ENV` too, rejecting anything that is not `development` or `production`."
  - "Match on the pair `(get(&lookup, \"GRADER_URL\"), get(&lookup, \"GRADER_TOKEN\"))` with four arms. The admin token's error reason should say what is wrong with it, not repeat it; and the grader's token belongs in a `Secret`."
time_limit_ms: 3000
```

```exercise
id: shutdown-inside-the-window
title: "Fix it: a shutdown that fits inside the kill window"
prompt: |
  `shutdown` runs when `SIGTERM` arrives. The platform sends `SIGKILL` 60 seconds later, so the
  service gives open connections 25 s (`limits.drain`) and then background tasks 30 s
  (`limits.tasks`). This version waits for the background tasks first, with one combined deadline,
  while the server keeps accepting; then it waits for connections with no deadline at all, and it
  never cancels a task that outlives its deadline.

  Make it shut down in this order:

  1. stop accepting at once;
  2. wait for open connections to close, for at most `limits.drain`;
  3. then wait for the background tasks, for at most `limits.tasks` counted from the end of the
     drain (requests still in flight during the drain may start tasks, which is why this stage
     comes second);
  4. cancel any task still running before returning, and report how each stage ended.

  Leave `Server`, `Connection`, `Limits`, `Outcome` and `Report` as they are. The tests run on
  Tokio's paused clock, so their timings are exact. Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::time::Duration;

    use tokio::sync::watch;
    use tokio::task::JoinSet;

    /// A stand-in for the HTTP server: whether it accepts new connections, and
    /// how many are open. Leave it as it is.
    #[derive(Clone)]
    pub struct Server {
        state: watch::Sender<(bool, usize)>,
    }

    /// An open connection. Dropping it closes it.
    pub struct Connection {
        server: Server,
    }

    impl Drop for Connection {
        fn drop(&mut self) {
            self.server.state.send_modify(|(_, open)| *open -= 1);
        }
    }

    impl Default for Server {
        fn default() -> Server {
            Server::new()
        }
    }

    impl Server {
        pub fn new() -> Server {
            Server {
                state: watch::Sender::new((true, 0)),
            }
        }

        /// A new connection, or `None` once the server has stopped accepting.
        pub fn connect(&self) -> Option<Connection> {
            let mut accepted = false;
            self.state.send_modify(|(accepting, open)| {
                if *accepting {
                    *open += 1;
                    accepted = true;
                }
            });
            accepted.then(|| Connection {
                server: self.clone(),
            })
        }

        /// Closes the listener. Open connections are not touched.
        pub fn stop_accepting(&self) {
            self.state.send_modify(|(accepting, _)| *accepting = false);
        }

        pub fn open_connections(&self) -> usize {
            self.state.borrow().1
        }

        /// Resolves once no connection is open.
        pub async fn all_closed(&self) {
            let mut rx = self.state.subscribe();
            let _ = rx.wait_for(|(_, open)| *open == 0).await;
        }
    }

    /// How long each stage of shutdown may take.
    #[derive(Debug, Clone, Copy)]
    pub struct Limits {
        pub drain: Duration,
        pub tasks: Duration,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Outcome {
        /// Everything finished on its own.
        Clean,
        /// The deadline passed first; what was left was abandoned.
        TimedOut,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Report {
        pub drain: Outcome,
        pub tasks: Outcome,
    }

    /// Called when SIGTERM arrives. Stops accepting at once, lets open
    /// connections finish for at most `limits.drain`, then lets background
    /// tasks finish for at most `limits.tasks`, and cancels any still running
    /// before it returns.
    pub async fn shutdown(server: &Server, tasks: &mut JoinSet<()>, limits: Limits) -> Report {
        // Let the background work finish first, then close the doors.
        let finished = tokio::time::timeout(limits.drain + limits.tasks, async {
            while tasks.join_next().await.is_some() {}
        })
        .await;
        server.stop_accepting();
        server.all_closed().await;
        Report {
            drain: Outcome::Clean,
            tasks: if finished.is_ok() {
                Outcome::Clean
            } else {
                Outcome::TimedOut
            },
        }
    }
test_file:
  rust: |
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use exercise::*;
    use tokio::task::JoinSet;
    use tokio::time::{Instant, sleep};

    /// Railway's kill window for this service is 60 s.
    const LIMITS: Limits = Limits {
        drain: Duration::from_secs(25),
        tasks: Duration::from_secs(30),
    };

    /// Runs `shutdown` and measures it on the paused clock. Fails the test,
    /// instead of hanging, if it has not returned after 600 simulated seconds.
    async fn timed(server: &Server, tasks: &mut JoinSet<()>) -> (Report, Duration) {
        let began = Instant::now();
        let report = tokio::time::timeout(Duration::from_secs(600), shutdown(server, tasks, LIMITS))
            .await
            .expect("shutdown was still running after 600 s: something waits without a deadline");
        (report, began.elapsed())
    }

    /// A request that holds its connection for `secs`, then responds.
    fn in_flight(server: &Server, secs: u64) {
        let conn = server.connect().expect("the server is accepting");
        tokio::spawn(async move {
            sleep(Duration::from_secs(secs)).await;
            drop(conn);
        });
    }

    #[tokio::test(start_paused = true)]
    async fn an_idle_server_shuts_down_at_once() {
        let server = Server::new();
        let mut tasks = JoinSet::new();
        let (report, took) = timed(&server, &mut tasks).await;
        let clean = Report {
            drain: Outcome::Clean,
            tasks: Outcome::Clean,
        };
        assert_eq!(report, clean);
        assert_eq!(
            took,
            Duration::ZERO,
            "nothing to wait for, but took {took:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn new_connections_are_refused_as_soon_as_shutdown_starts() {
        let server = Server::new();
        let mut tasks = JoinSet::new();
        tasks.spawn(sleep(Duration::from_secs(10)));
        let probe = async {
            sleep(Duration::from_millis(1)).await;
            server.connect().is_none()
        };
        let (_, refused) = tokio::join!(timed(&server, &mut tasks), probe);
        assert!(
            refused,
            "1 ms after shutdown began the server still accepted a connection"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_in_flight_request_finishes_before_shutdown_returns() {
        let server = Server::new();
        in_flight(&server, 5);
        let mut tasks = JoinSet::new();
        let (report, took) = timed(&server, &mut tasks).await;
        assert_eq!(report.drain, Outcome::Clean);
        assert_eq!(
            server.open_connections(),
            0,
            "returned with a request in flight"
        );
        assert_eq!(took, Duration::from_secs(5), "the request took 5 s");
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_connection_is_abandoned_at_the_drain_deadline() {
        let server = Server::new();
        let _stalled = server.connect().expect("the server is accepting");
        let mut tasks = JoinSet::new();
        let (report, took) = timed(&server, &mut tasks).await;
        assert_eq!(report.drain, Outcome::TimedOut);
        assert_eq!(
            took, LIMITS.drain,
            "expected to give up after the 25 s drain"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn background_tasks_get_their_own_deadline_after_the_drain() {
        let server = Server::new();
        let _stalled = server.connect().expect("the server is accepting");
        let mut tasks = JoinSet::new();
        // Still persisting when the drain gives up at 25 s; done at 45 s, inside
        // the task deadline at 25 + 30 = 55 s.
        tasks.spawn(sleep(Duration::from_secs(45)));
        let (report, took) = timed(&server, &mut tasks).await;
        let expected = Report {
            drain: Outcome::TimedOut,
            tasks: Outcome::Clean,
        };
        assert_eq!(report, expected);
        assert_eq!(took, Duration::from_secs(45));
    }

    #[tokio::test(start_paused = true)]
    async fn a_hung_task_is_cancelled_before_shutdown_returns() {
        struct SetOnDrop(Arc<AtomicBool>);
        impl Drop for SetOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let guard = SetOnDrop(cancelled.clone());
        let server = Server::new();
        let mut tasks = JoinSet::new();
        tasks.spawn(async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        });
        let (report, took) = timed(&server, &mut tasks).await;
        assert_eq!(report.tasks, Outcome::TimedOut);
        assert_eq!(
            took, LIMITS.tasks,
            "no connections, so only the 30 s task deadline"
        );
        assert!(
            cancelled.load(Ordering::SeqCst),
            "the hung task was still alive when shutdown returned"
        );
        assert!(tasks.is_empty(), "{} task(s) left in the set", tasks.len());
    }

    #[tokio::test(start_paused = true)]
    async fn the_worst_case_fits_inside_the_60_second_kill_window() {
        let server = Server::new();
        let _stalled = server.connect().expect("the server is accepting");
        let mut tasks = JoinSet::new();
        tasks.spawn(std::future::pending::<()>());
        let (report, took) = timed(&server, &mut tasks).await;
        let expected = Report {
            drain: Outcome::TimedOut,
            tasks: Outcome::TimedOut,
        };
        assert_eq!(report, expected);
        assert_eq!(took, LIMITS.drain + LIMITS.tasks, "25 s + 30 s");
        assert!(took < Duration::from_secs(60), "SIGKILL arrives at 60 s");
    }
hints:
  - "Call `server.stop_accepting()` first. Then `tokio::time::timeout(limits.drain, server.all_closed())`: `Ok` is a clean drain, `Err` means the deadline passed."
  - "For the second stage, wrap `while tasks.join_next().await.is_some() {}` in its own `timeout(limits.tasks, …)`, started only after the first stage has finished."
  - "Dropping the `timeout` future stops waiting, but the tasks keep running in the set. `tasks.shutdown().await` aborts every task left and waits until each has been dropped."
time_limit_ms: 3000
```

## Senior signals

- You load configuration once, from an injectable lookup, into real types, and every failure names the variable; no handler ever reads the environment.
- You treat a silent default for a malformed value, and a catch-all when parsing an environment name, as bugs.
- You can name the four doors a secret leaks through (`Debug`, error messages, the repository, timing) and what closes each: `SecretString`, scrubbing library errors, `preserve()`-style platform variables, a constant-time comparison of digests.
- You order boot so that the first successful readiness check proves what you need it to (here, a current schema), and you decide per dependency whether its absence is fatal, a degraded feature or a retry.
- You keep liveness free of dependencies and know what your platform does with each probe (Railway checks only at deploy time; Kubernetes probes for the pod's life).
- You know that PID 1 ignores `SIGTERM` without a handler, that `with_graceful_shutdown` has no deadline of its own, and you add up every stage of shutdown against the platform's kill window, flushes included.
- You size Tokio's worker pool from the CPU you pay for, not from what `available_parallelism` reports inside a large quota.

## Check yourself

```quiz
- q: |-
    A service starts with `APP_ENV=prodution` (sic). What does it do?

    ```rust
    #[derive(Debug, PartialEq)]
    enum Env {
        Development,
        Production,
    }

    fn env_from(raw: Option<&str>) -> Env {
        match raw {
            Some("production") | Some("prod") => Env::Production,
            _ => Env::Development,
        }
    }

    fn main() {
        println!("{:?}", env_from(Some("prodution")));
    }
    ```
  options: ["Prints `Development`, and every production-only check is skipped", "Prints `Production`, because the match tolerates a near miss", "Panics at start-up, because no arm matches the typo", "Fails to compile, because the match is not exhaustive"]
  answer: 0
  explanation: >-
    The catch-all arm maps every unknown string, typos included, to Development, so the process starts with development behaviour and nothing reports it. The match is exhaustive because of the wildcard, so it compiles and cannot panic. Parsing into the enum with FromStr and rejecting unknown values turns the typo into a boot failure that names APP_ENV.
- q: >-
    A Rust service is the entrypoint of a distroless container (no shell, no init), so it runs as PID 1. It never installs a SIGTERM handler. The platform sends SIGTERM and SIGKILL 30 seconds later. What happens to requests in flight?
  options: ["They are cut 30 s later by SIGKILL, because PID 1 ignores SIGTERM", "They finish, because Tokio installs a SIGTERM handler by default", "They finish, because the default action of SIGTERM drains first", "They are cut at once, because SIGTERM terminates the process"]
  answer: 0
  explanation: >-
    The kernel delivers a signal to a PID namespace's init process from outside only if it has a handler for it, so the default "terminate" never happens: the process keeps serving, still accepting new requests, until SIGKILL cuts everything after 30 s. Tokio installs no handler unless you call tokio::signal. As an ordinary process the same binary would die at once with status 143; neither case drains anything.
- q: |-
    Reviewing a health endpoint, which change do you ask for?

    ```rust
    use axum::http::StatusCode;

    pub struct Db;

    impl Db {
        pub async fn ping(&self) -> Result<(), String> {
            Ok(())
        }
    }

    /// Registered as the Kubernetes liveness probe.
    pub async fn healthz(db: &Db) -> StatusCode {
        match db.ping().await {
            Ok(()) => StatusCode::OK,
            Err(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
    ```
  options: ["Return 500 instead of 503, since a failed query is an internal error", "Cache the database result for a minute so the probe is cheaper", "Add a check of every downstream service so the probe is complete", "Stop checking the database here, and check it in the readiness probe"]
  answer: 3
  explanation: >-
    A failing liveness probe restarts the container, and a database outage would fail it on every pod at once: restarts cannot fix the database and add load as pods come back. Liveness should reflect only whether this process can make progress; readiness, which removes a pod from traffic without restarting it, is where a dependency check belongs. Checking more dependencies in liveness widens the blast radius, and caching hides the state the probe exists to report.
- q: >-
    A service sets RAILWAY_DEPLOYMENT_DRAINING_SECONDS to 60. After SIGTERM it drains connections for up to 25 s, then waits up to 30 s for background tasks, then flushes traces and then metrics with a 5 s timeout each. When can SIGKILL arrive before the process exits?
  options: ["Only if both flushes hang after both stages time out, at 65 s", "Always, because the flushes run after the window has started", "Never: 25 + 30 is 55 s, inside the 60 s window", "Only if a single request takes longer than 60 s to finish"]
  answer: 0
  explanation: >-
    Each stage is bounded, so the worst case is the sum of all bounds: 25 + 30 + 5 + 5 = 65 s, which exceeds 60 s, so SIGKILL lands during the metrics flush. Counting only the two named stages gives 55 s and misses the flushes. A request longer than the window is abandoned at the 25 s drain deadline, not at 60 s. The fix is to budget the flushes inside the window, for example 25 + 20 + 10.
- q: |-
    What does this program print when run with `PORT=80800` in the environment?

    ```rust
    fn main() {
        let port: u16 = std::env::var("PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8080);
        println!("listening on {port}");
    }
    ```
  options: ["`listening on 8080`, with no sign that PORT was wrong", "An error from main, since `parse` failed on the value", "A panic naming PORT, because the value does not fit", "`listening on 14264`, since 80800 wraps around in a u16"]
  answer: 0
  explanation: >-
    parse::<u16>() returns Err for 80800 (number too large), and .ok() turns that Err into None, so unwrap_or supplies 8080: the operator's value is discarded without a word. Parsing never wraps; the check is exact. Nothing panics and main returns (), so there is no error to print. Keeping the Result, as Result<Option<u16>, ConfigError> with transpose, makes the typo a boot failure that names PORT.
```
