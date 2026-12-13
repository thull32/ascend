//! Logs: one JSON object per line on stdout (SPEC.md, "Logs").

use tracing::level_filters::LevelFilter;

/// Installs the process's subscriber: JSON lines on stdout, at `level` and
/// above. Each line has `timestamp`, `level`, `target`, the event's fields at
/// the top level (`message` among them), and the fields of the span it was
/// written in under `span`: `span.request_id` for a request's lines. Call it
/// once, from `main`; a library never installs a subscriber.
pub fn init(level: LevelFilter) {
    tracing_subscriber::fmt()
        .json()
        .with_max_level(level)
        .flatten_event(true)
        .with_current_span(true)
        .with_span_list(false)
        .with_writer(std::io::stdout)
        .init();
}
