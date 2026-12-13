//! The signals that ask a process to stop.

use std::future::Future;
use std::io;

/// Installs handlers for SIGTERM and SIGINT, and returns a future that
/// completes with the name of the first of them to arrive.
///
/// The handlers are installed by this call, not when the future is first
/// polled: call it at start-up, so that a signal that comes early is not
/// lost, and await the future when there is something to stop.
#[cfg(unix)]
pub fn signalled() -> io::Result<impl Future<Output = &'static str>> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => "SIGTERM",
            _ = int.recv() => "SIGINT",
        }
    })
}

/// Ctrl-C, where there are no Unix signals.
#[cfg(not(unix))]
pub fn signalled() -> io::Result<impl Future<Output = &'static str>> {
    Ok(async {
        // If the handler cannot be installed, never stop: the process is
        // still killable.
        match tokio::signal::ctrl_c().await {
            Ok(()) => "Ctrl-C",
            Err(_) => std::future::pending().await,
        }
    })
}
