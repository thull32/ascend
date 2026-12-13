//! What happens around every request: an id, a span, metrics and a log line.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;

use super::App;
use crate::store::Store;

/// Middleware (`axum::middleware::from_fn_with_state`).
///
/// Milestone 2: give the request an id (its own `X-Request-Id` if it follows
/// the spec's rule, otherwise a new one) and put it on the response. Milestone
/// 5: run the request in a span that carries the id, so that every log line
/// written while serving it has it; count it in the metrics by route
/// template (`MatchedPath`, or `unmatched`); write one access log line; and
/// log a 5xx's detail at level error. A handler's panic is such a 5xx too:
/// the router's panic net, a layer inside this one, turns it into a 500, so
/// this middleware still logs and counts the request.
pub(super) async fn observe<S: Store>(
    State(app): State<Arc<App<S>>>,
    req: Request,
    next: Next,
) -> Response {
    todo!("milestones 2 and 5: request id, span, metrics, access log")
}
