//! `jobq`: a durable job queue with an HTTP API, backed by Postgres, and a
//! worker that runs its jobs. `SPEC.md` (one directory up from this project)
//! is the contract; `README.md` says what to build in which milestone.
//!
//! The library holds everything; the two binaries, `jobq` (`src/main.rs`)
//! and `jobq-worker` (`src/bin/jobq-worker.rs`), read their configuration,
//! wire the pieces together and run them. From the inside out:
//!
//! - [`job`] and [`rules`]: the job, its state machine and the API's
//!   validated values, with no I/O (milestone 1);
//! - [`Error`]: the one error type, which the API maps to HTTP;
//! - [`store`]: the [`Store`](store::Store) trait, kept in memory or in
//!   Postgres (milestones 2 and 3);
//! - [`api`] and [`serve`]: the HTTP API and the server that runs it, with its
//!   timeouts and graceful shutdown (milestones 2 and 4);
//! - [`worker`]: claims jobs over HTTP and runs them (milestone 4);
//! - [`config`], [`telemetry`] and [`shutdown`]: environment variables, JSON
//!   logs and signals (milestone 5).

// The starter is signatures waiting for bodies: every `todo!()` is code to
// write, and until it is written, parameters go unused (or unconsumed) and
// pieces are not yet wired to each other. Delete this allowance once the
// last `todo!()` is gone; from then on clippy holds you to the same bar as
// everyone else.
#![allow(
    clippy::todo,
    unused_variables,
    dead_code,
    clippy::unused_async,
    clippy::needless_pass_by_value
)]

pub mod api;
pub mod config;
mod error;
pub mod job;
pub mod rules;
pub mod serve;
pub mod shutdown;
pub mod store;
pub mod telemetry;
pub mod worker;

pub use error::{BoxError, Error};
