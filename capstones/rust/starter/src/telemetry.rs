//! Logs: one JSON object per line on stdout (SPEC.md, "Logs").

use tracing::level_filters::LevelFilter;

/// Installs the process's `tracing` subscriber: JSON lines on stdout, at
/// `level` and above, with the fields of the current span (a request's
/// `request_id`) on every line. Call it once, from `main`; a library never
/// installs a subscriber.
pub fn init(level: LevelFilter) {
    todo!("milestone 5: tracing_subscriber::fmt().json()...")
}
