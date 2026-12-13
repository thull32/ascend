//! The signals that ask a process to stop.

use std::future::Future;
use std::io;

/// Installs handlers for SIGTERM and SIGINT, and returns a future that
/// completes with the name of the first of them to arrive.
///
/// Milestone 4. Install the handlers in this call, not when the future is
/// first polled, so that a signal that comes early is not lost
/// (`tokio::signal::unix::signal`).
pub fn signalled() -> io::Result<impl Future<Output = &'static str>> {
    Ok(async { todo!("milestone 4: wait for SIGTERM or SIGINT") })
}
