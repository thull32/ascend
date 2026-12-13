//! The API's Prometheus metrics (SPEC.md, "Metrics").
//!
//! They are kept in a [`Registry`] of their own rather than the `prometheus`
//! crate's global one, so that each router (each test's, too) counts only
//! its own requests. Labels are bounded on purpose: route templates, never
//! paths, and queue names only on the job counters, which the spec asks for.

use std::time::Duration;

use prometheus::{
    Encoder, HistogramOpts, HistogramVec, IntCounterVec, Opts, Registry, TextEncoder,
};

use crate::job::Job;
use crate::rules::QueueName;

pub(super) struct Metrics {
    registry: Registry,
    requests: IntCounterVec,
    duration: HistogramVec,
    enqueued: IntCounterVec,
    finished: IntCounterVec,
}

impl Metrics {
    // The names, labels and buckets below are constants, so registering them
    // cannot fail; `every_metric_registers` checks it.
    #[allow(clippy::expect_used)]
    pub(super) fn new() -> Self {
        let counter = |name: &str, help: &str, labels: &[&str]| {
            IntCounterVec::new(Opts::new(name, help), labels).expect("a valid counter")
        };
        let metrics = Metrics {
            registry: Registry::new(),
            requests: counter(
                "jobq_http_requests_total",
                "HTTP responses, by method, route template and status.",
                &["method", "route", "status"],
            ),
            duration: HistogramVec::new(
                HistogramOpts::new(
                    "jobq_http_request_duration_seconds",
                    "Time to serve an HTTP request, by method and route template.",
                ),
                &["method", "route"],
            )
            .expect("a valid histogram"),
            enqueued: counter(
                "jobq_jobs_enqueued_total",
                "Jobs created, by queue.",
                &["queue"],
            ),
            finished: counter(
                "jobq_jobs_finished_total",
                "Jobs this process moved into a terminal state, by queue and state.",
                &["queue", "state"],
            ),
        };
        for collector in [&metrics.requests, &metrics.enqueued, &metrics.finished] {
            metrics
                .registry
                .register(Box::new(collector.clone()))
                .expect("a new name");
        }
        metrics
            .registry
            .register(Box::new(metrics.duration.clone()))
            .expect("a new name");
        metrics
    }

    /// Counts a response. `route` is the matched path template, or
    /// `unmatched`.
    pub(super) fn request(&self, method: &str, route: &str, status: u16, elapsed: Duration) {
        self.requests
            .with_label_values(&[method, route, &status.to_string()])
            .inc();
        self.duration
            .with_label_values(&[method, route])
            .observe(elapsed.as_secs_f64());
    }

    /// Counts a job created by an enqueue.
    pub(super) fn enqueued(&self, queue: &QueueName) {
        self.enqueued.with_label_values(&[queue.as_str()]).inc();
    }

    /// Counts a job this process moved into a terminal state.
    pub(super) fn finished(&self, job: &Job) {
        let state = job.state.name();
        if state.is_terminal() {
            self.finished
                .with_label_values(&[job.queue.as_str(), state.as_str()])
                .inc();
        }
    }

    /// The metrics in the Prometheus text format, and its content type.
    pub(super) fn render(&self) -> Result<(String, String), prometheus::Error> {
        let encoder = TextEncoder::new();
        let mut text = Vec::new();
        encoder.encode(&self.registry.gather(), &mut text)?;
        // The text encoder writes UTF-8: names, labels and numbers.
        Ok((
            encoder.format_type().to_owned(),
            String::from_utf8_lossy(&text).into_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_metric_registers_and_renders() {
        let metrics = Metrics::new();
        metrics.request("GET", "/v1/jobs/{id}", 200, Duration::from_millis(3));
        let (content_type, text) = metrics.render().unwrap();
        assert!(content_type.starts_with("text/plain"), "{content_type}");
        assert!(text.contains(
            r#"jobq_http_requests_total{method="GET",route="/v1/jobs/{id}",status="200"} 1"#
        ));
        assert!(text.contains(r#"jobq_http_request_duration_seconds_bucket{method="GET",route="/v1/jobs/{id}",le="+Inf"} 1"#));
    }
}
