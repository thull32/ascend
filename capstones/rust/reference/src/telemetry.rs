//! Logs: one JSON object per line on stdout (SPEC.md, "Logs"), and the panic
//! hook that keeps a request's panic for that log.

use std::backtrace::Backtrace;
use std::cell::RefCell;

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

thread_local! {
    /// Where this thread's last panic inside a request happened, and its
    /// backtrace, until the API's panic net takes it.
    static REQUEST_PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Installs the server's panic hook; `main` calls it after [`init`]. A panic
/// inside a request (while
/// `observe`'s `request` span is the current one) is not printed: its location
/// and backtrace are kept for [`take_request_panic`], which the API's panic net
/// calls on the same thread, so that `observe` logs the panic once, as JSON,
/// under the request's id, like any other 5xx. A panic anywhere else goes to
/// the hook that was there before, Rust's default printout to stderr.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let in_request = tracing::Span::current()
            .metadata()
            .is_some_and(|span| span.name() == "request");
        if !in_request {
            previous(info);
            return;
        }
        let location = info
            .location()
            .map_or_else(String::new, |at| format!(" at {at}"));
        let trace = format!("{location}\n{}", Backtrace::force_capture());
        REQUEST_PANIC.with(|kept| *kept.borrow_mut() = Some(trace));
    }));
}

/// The location and backtrace of this thread's last panic inside a request,
/// if the hook from [`install_panic_hook`] kept one; taking it clears it.
#[must_use]
pub fn take_request_panic() -> Option<String> {
    REQUEST_PANIC.with(|kept| kept.borrow_mut().take())
}
