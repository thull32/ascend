//! The API's Prometheus metrics (SPEC.md, "Metrics").

/// Milestone 5. The four metrics of SPEC.md, in a registry of this router's
/// own (not a process-wide one: then each test's router counts only its own
/// requests), rendered in the Prometheus text format for `GET /metrics`.
/// Labels must stay bounded: route templates, never paths. Give it the
/// methods the handlers and `observe` need.
///
/// Until milestone 5 it is empty and records nothing, so that milestone 2's
/// `App` can hold one: `new` works as given, and the router builds.
pub(super) struct Metrics {}

impl Metrics {
    /// An empty `Metrics` for now. Milestone 5: register
    /// `jobq_http_requests_total`, `jobq_http_request_duration_seconds`,
    /// `jobq_jobs_enqueued_total` and `jobq_jobs_finished_total` here.
    pub(super) fn new() -> Self {
        Self {}
    }
}
