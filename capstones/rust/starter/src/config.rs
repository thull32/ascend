//! Configuration from the environment, for both programs.
//!
//! Milestone 5. Until then, read each variable plainly as its milestone needs
//! it (`std::env::var` with SPEC.md's default; the starter README lists which
//! milestone's checks set which variables). Then design a
//! typed struct for each program, `ServerConfig` and `WorkerConfig`, read
//! once at start-up from the variables in SPEC.md's tables: nothing else in
//! the crate reads the environment. A bad value stops the program with a
//! message naming its variable; reporting every bad variable at once, not
//! just the first, is kinder. Read through a lookup function
//! (`impl Fn(&str) -> Option<String>`), so that tests pass a map instead of
//! changing the process's environment.
//!
//! The server's configuration holds the database password: do not derive
//! `Debug` for it (or write one that leaves the password out), and never
//! quote `DATABASE_URL` in an error. The worker's part of its configuration
//! is `worker::Config`.

/// Everything wrong with a configuration, one line per variable.
#[derive(Debug, thiserror::Error)]
#[error("{}", .0.join("\n"))]
pub struct ConfigError(Vec<String>);
