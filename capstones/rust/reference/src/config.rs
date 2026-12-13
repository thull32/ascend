//! Configuration from the environment, for both programs.
//!
//! Each program's configuration is read once, at start-up, into a typed
//! struct: nothing else in the crate reads an environment variable. Reading
//! goes on past the first bad variable, so that a misconfigured process
//! reports every mistake at once, each naming its variable. Reading goes
//! through a lookup function, so tests pass a map instead of touching the
//! process's environment.

use std::fmt;
use std::ops::RangeInclusive;
use std::str::FromStr;
use std::time::Duration;

use reqwest::Url;
use sqlx::postgres::PgConnectOptions;
use tracing::level_filters::LevelFilter;

use crate::rules::{QueueName, WorkerId};
use crate::worker;

/// Everything wrong with a configuration, one line per variable.
#[derive(Debug, thiserror::Error)]
#[error("{}", .0.join("\n"))]
pub struct ConfigError(Vec<String>);

/// The server's configuration (SPEC.md, "The server process").
pub struct ServerConfig {
    /// Where the database is. Holds the password: never logged (see `Debug`).
    pub database: PgConnectOptions,
    /// `host:port` to listen on.
    pub addr: String,
    /// The least severe level logged.
    pub log_level: LevelFilter,
    /// The base of the backoff after a failed attempt.
    pub backoff_base: Duration,
    /// How long a shutdown waits for requests in flight.
    pub shutdown_timeout: Duration,
    /// The timeout of every database operation.
    pub db_timeout: Duration,
}

impl ServerConfig {
    /// Reads the process's environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Reads variables through `lookup`.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let mut env = Env::new(lookup);
        let database = env.required("DATABASE_URL", parse_database_url);
        let addr = env.optional("JOBQ_ADDR", "127.0.0.1:8080".to_owned(), parse_addr);
        let log_level = env.log_level();
        let backoff_base = env.millis("JOBQ_BACKOFF_SCALE_MS", 1000, 1..=60_000);
        let shutdown_timeout = env.millis("JOBQ_SHUTDOWN_TIMEOUT_MS", 10_000, 0..=3_600_000);
        let db_timeout = env.millis("JOBQ_DB_TIMEOUT_MS", 5000, 1..=60_000);
        // Each read is `None` exactly when it recorded a problem.
        let (
            Some(database),
            Some(addr),
            Some(log_level),
            Some(backoff_base),
            Some(shutdown_timeout),
            Some(db_timeout),
        ) = (
            database,
            addr,
            log_level,
            backoff_base,
            shutdown_timeout,
            db_timeout,
        )
        else {
            return Err(env.into_error());
        };
        Ok(ServerConfig {
            database,
            addr,
            log_level,
            backoff_base,
            shutdown_timeout,
            db_timeout,
        })
    }
}

impl fmt::Debug for ServerConfig {
    /// Shows where the database is, but not the credentials.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let db = &self.database;
        f.debug_struct("ServerConfig")
            .field(
                "database",
                &format_args!(
                    "{}:{}/{}",
                    db.get_host(),
                    db.get_port(),
                    db.get_database().unwrap_or("")
                ),
            )
            .field("addr", &self.addr)
            .field("log_level", &self.log_level)
            .field("backoff_base", &self.backoff_base)
            .field("shutdown_timeout", &self.shutdown_timeout)
            .field("db_timeout", &self.db_timeout)
            .finish()
    }
}

/// The worker's configuration (SPEC.md, "The worker").
#[derive(Debug)]
pub struct WorkerConfig {
    /// The server's base URL.
    pub url: Url,
    /// The least severe level logged.
    pub log_level: LevelFilter,
    /// What the worker works on, and how.
    pub worker: worker::Config,
}

impl WorkerConfig {
    /// Reads the process's environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Reads variables through `lookup`.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let mut env = Env::new(lookup);
        let url = env.required("JOBQ_URL", parse_url);
        let queue = env.required("JOBQ_QUEUE", |v| {
            v.parse::<QueueName>().map_err(|e| e.to_string())
        });
        let id = env.get("JOBQ_WORKER_ID").unwrap_or_else(default_worker_id);
        let id = env.check(
            "JOBQ_WORKER_ID",
            id.parse::<WorkerId>().map_err(|e| e.to_string()),
        );
        let concurrency = env.integer("JOBQ_CONCURRENCY", 4, 1..=100);
        let lease = env
            .integer("JOBQ_LEASE_SECONDS", 30, 1..=3600)
            .map(Duration::from_secs);
        let poll = env.millis("JOBQ_POLL_MS", 200, 10..=60_000);
        let shutdown_timeout = env.millis("JOBQ_SHUTDOWN_TIMEOUT_MS", 10_000, 0..=3_600_000);
        let log_level = env.log_level();
        let (
            Some(url),
            Some(queue),
            Some(id),
            Some(concurrency),
            Some(lease),
            Some(poll),
            Some(shutdown_timeout),
            Some(log_level),
        ) = (
            url,
            queue,
            id,
            concurrency,
            lease,
            poll,
            shutdown_timeout,
            log_level,
        )
        else {
            return Err(env.into_error());
        };
        Ok(WorkerConfig {
            url,
            log_level,
            worker: worker::Config {
                queue,
                id,
                concurrency,
                lease,
                poll,
                shutdown_timeout,
            },
        })
    }
}

/// The worker's name when `JOBQ_WORKER_ID` is unset: `<hostname>-<pid>`,
/// unique enough to tell workers apart in leases and logs. Linux keeps the
/// host's name in `/proc` (the standard library has no call for it);
/// elsewhere the worker is `worker-<pid>`.
fn default_worker_id() -> String {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let host = match host.trim() {
        "" => "worker",
        name => name,
    };
    format!("{host}-{}", std::process::id())
}

fn parse_database_url(value: &str) -> Result<PgConnectOptions, String> {
    // The message never quotes the value: it holds the password.
    let usage = "must be a postgres:// URL, postgres://user:password@host:port/db";
    if !(value.starts_with("postgres://") || value.starts_with("postgresql://")) {
        return Err(usage.to_owned());
    }
    PgConnectOptions::from_str(value).map_err(|_| usage.to_owned())
}

fn parse_addr(value: &str) -> Result<String, String> {
    match value.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && port.parse::<u16>().is_ok() => {
            Ok(value.to_owned())
        }
        _ => Err(format!(
            "must be host:port, such as 127.0.0.1:8080, not {value:?}"
        )),
    }
}

fn parse_url(value: &str) -> Result<Url, String> {
    match Url::parse(value) {
        Ok(url) if matches!(url.scheme(), "http" | "https") && url.has_host() => Ok(url),
        _ => Err(format!("must be an http:// or https:// URL, not {value:?}")),
    }
}

/// Reads variables and remembers what was wrong with them. Every read
/// returns `Some` with the value (or the default) or, after recording a
/// problem, `None`. An empty variable counts as unset.
struct Env<F> {
    lookup: F,
    problems: Vec<String>,
}

impl<F: Fn(&str) -> Option<String>> Env<F> {
    fn new(lookup: F) -> Self {
        Env {
            lookup,
            problems: Vec::new(),
        }
    }

    fn into_error(self) -> ConfigError {
        ConfigError(self.problems)
    }

    fn get(&self, name: &str) -> Option<String> {
        (self.lookup)(name).filter(|value| !value.is_empty())
    }

    fn check<T>(&mut self, name: &str, parsed: Result<T, String>) -> Option<T> {
        parsed
            .map_err(|problem| self.problems.push(format!("{name}: {problem}")))
            .ok()
    }

    fn required<T>(
        &mut self,
        name: &str,
        parse: impl FnOnce(&str) -> Result<T, String>,
    ) -> Option<T> {
        match self.get(name) {
            Some(value) => self.check(name, parse(&value)),
            None => self.check(name, Err("is required".to_owned())),
        }
    }

    fn optional<T>(
        &mut self,
        name: &str,
        default: T,
        parse: impl FnOnce(&str) -> Result<T, String>,
    ) -> Option<T> {
        match self.get(name) {
            Some(value) => self.check(name, parse(&value)),
            None => Some(default),
        }
    }

    fn integer<T: TryFrom<u64>>(
        &mut self,
        name: &str,
        default: T,
        range: RangeInclusive<u64>,
    ) -> Option<T> {
        self.optional(name, default, |value| {
            value
                .parse()
                .ok()
                .filter(|n| range.contains(n))
                .and_then(|n| T::try_from(n).ok())
                .ok_or_else(|| {
                    format!(
                        "must be an integer from {} to {}, not {value:?}",
                        range.start(),
                        range.end()
                    )
                })
        })
    }

    fn millis(&mut self, name: &str, default: u64, range: RangeInclusive<u64>) -> Option<Duration> {
        self.integer(name, default, range)
            .map(Duration::from_millis)
    }

    fn log_level(&mut self) -> Option<LevelFilter> {
        self.optional("JOBQ_LOG_LEVEL", LevelFilter::INFO, |value| {
            match value.to_ascii_lowercase().as_str() {
                "debug" => Ok(LevelFilter::DEBUG),
                "info" => Ok(LevelFilter::INFO),
                "warn" => Ok(LevelFilter::WARN),
                "error" => Ok(LevelFilter::ERROR),
                _ => Err(format!("must be debug, info, warn or error, not {value:?}")),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn lookup(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| vars.get(name).cloned()
    }

    const DB: (&str, &str) = ("DATABASE_URL", "postgres://jobq:s3cret@localhost:5440/jobq");

    #[test]
    fn server_defaults() {
        let config = ServerConfig::from_lookup(lookup(&[DB])).unwrap();
        assert_eq!(config.addr, "127.0.0.1:8080");
        assert_eq!(config.log_level, LevelFilter::INFO);
        assert_eq!(config.backoff_base, Duration::from_secs(1));
        assert_eq!(config.shutdown_timeout, Duration::from_secs(10));
        assert_eq!(config.db_timeout, Duration::from_secs(5));
        assert_eq!(config.database.get_port(), 5440);
    }

    #[test]
    fn server_settings() {
        let config = ServerConfig::from_lookup(lookup(&[
            DB,
            ("JOBQ_ADDR", "0.0.0.0:18400"),
            ("JOBQ_LOG_LEVEL", "WARN"),
            ("JOBQ_BACKOFF_SCALE_MS", "20"),
            ("JOBQ_SHUTDOWN_TIMEOUT_MS", "0"),
            ("JOBQ_DB_TIMEOUT_MS", "500"),
        ]))
        .unwrap();
        assert_eq!(config.addr, "0.0.0.0:18400");
        assert_eq!(config.log_level, LevelFilter::WARN);
        assert_eq!(config.backoff_base, Duration::from_millis(20));
        assert_eq!(config.shutdown_timeout, Duration::ZERO);
        assert_eq!(config.db_timeout, Duration::from_millis(500));
    }

    #[test]
    fn every_bad_server_variable_is_named() {
        let cases = [
            ("DATABASE_URL", ""),
            ("DATABASE_URL", "mysql://jobq:s3cret@localhost/jobq"),
            ("JOBQ_ADDR", "nonsense"),
            ("JOBQ_ADDR", "127.0.0.1:http-ish"),
            ("JOBQ_LOG_LEVEL", "loud"),
            ("JOBQ_BACKOFF_SCALE_MS", "soon"),
            ("JOBQ_BACKOFF_SCALE_MS", "0"),
            ("JOBQ_SHUTDOWN_TIMEOUT_MS", "-1"),
            ("JOBQ_DB_TIMEOUT_MS", "0"),
            ("JOBQ_DB_TIMEOUT_MS", "1.5"),
        ];
        for (name, value) in cases {
            let err = ServerConfig::from_lookup(lookup(&[DB, (name, value)]))
                .unwrap_err()
                .to_string();
            assert!(
                err.starts_with(&format!("{name}: ")),
                "{name}={value:?}: {err}"
            );
            assert!(!err.contains("s3cret"), "the password leaked: {err}");
        }
    }

    #[test]
    fn all_problems_are_reported_at_once() {
        let err =
            ServerConfig::from_lookup(lookup(&[("JOBQ_ADDR", "x"), ("JOBQ_LOG_LEVEL", "loud")]))
                .unwrap_err()
                .to_string();
        assert_eq!(err.lines().count(), 3, "{err}");
        for name in ["DATABASE_URL", "JOBQ_ADDR", "JOBQ_LOG_LEVEL"] {
            assert!(err.contains(name), "{err}");
        }
    }

    #[test]
    fn debug_hides_the_password() {
        let config = ServerConfig::from_lookup(lookup(&[DB])).unwrap();
        let shown = format!("{config:?}");
        assert!(shown.contains("localhost:5440/jobq"), "{shown}");
        assert!(!shown.contains("s3cret"), "{shown}");
    }

    const WORKER: [(&str, &str); 2] = [
        ("JOBQ_URL", "http://127.0.0.1:18400"),
        ("JOBQ_QUEUE", "emails"),
    ];

    #[test]
    fn worker_defaults() {
        let config = WorkerConfig::from_lookup(lookup(&WORKER)).unwrap();
        assert_eq!(config.url.as_str(), "http://127.0.0.1:18400/");
        let w = config.worker;
        assert_eq!(w.queue.as_str(), "emails");
        assert_eq!((w.concurrency, w.lease), (4, Duration::from_secs(30)));
        assert_eq!(w.poll, Duration::from_millis(200));
        assert_eq!(w.shutdown_timeout, Duration::from_secs(10));
        assert!(
            w.id.as_str().ends_with(&format!("-{}", std::process::id())),
            "{}",
            w.id
        );
    }

    #[test]
    fn every_bad_worker_variable_is_named() {
        let long_id = "w".repeat(129);
        let cases = [
            ("JOBQ_URL", ""),
            ("JOBQ_URL", "not a url"),
            ("JOBQ_URL", "ftp://host/"),
            ("JOBQ_QUEUE", ""),
            ("JOBQ_QUEUE", "Not Valid"),
            ("JOBQ_WORKER_ID", long_id.as_str()),
            ("JOBQ_CONCURRENCY", "0"),
            ("JOBQ_CONCURRENCY", "101"),
            ("JOBQ_CONCURRENCY", "many"),
            ("JOBQ_LEASE_SECONDS", "0"),
            ("JOBQ_LEASE_SECONDS", "3601"),
            ("JOBQ_POLL_MS", "5"),
            ("JOBQ_SHUTDOWN_TIMEOUT_MS", "-1"),
            ("JOBQ_LOG_LEVEL", "verbose"),
        ];
        for (name, value) in cases {
            let mut vars = WORKER.to_vec();
            vars.push((name, value));
            vars.retain(|(k, v)| *k != name || *v == value);
            let err = WorkerConfig::from_lookup(lookup(&vars))
                .unwrap_err()
                .to_string();
            assert!(
                err.starts_with(&format!("{name}: ")),
                "{name}={value:?}: {err}"
            );
        }
    }
}
