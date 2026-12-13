//! The built-in job kinds (SPEC.md, "Job kinds"), which exist so that the
//! conformance suite can observe the worker.

use serde_json::Value;

use super::ClaimedJob;
use crate::job::Failure;

/// Runs a job by the kind its payload names: `echo`, `sleep`, `fail` and
/// `flaky`. An unknown or missing kind, or a payload its kind cannot use,
/// fails permanently, with a message that says what is wrong.
///
/// Milestone 4. The worker drops this future when the job's lease is lost or
/// the shutdown runs out of time, so `sleep` must stop when dropped
/// (`tokio::time::sleep` does).
pub(super) async fn run(job: &ClaimedJob) -> Result<Value, Failure> {
    todo!("milestone 4: dispatch on payload.kind; serde structs per kind read their payloads")
}
