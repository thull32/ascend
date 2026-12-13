//! What happens around every request: an id, a span, metrics and a log line.

use std::sync::Arc;

use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use tokio::time::Instant;
use tracing::{Instrument, error, info, info_span};
use uuid::Uuid;

use super::App;
use super::error::Report;
use crate::store::Store;

static X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Gives the request an id (its own, if it sent a sane one), runs it in a
/// span that carries the id, so that every log line written while serving it
/// has the id, then records the outcome in the metrics and the access log.
/// A failed request's detail is logged here, once, at level error.
pub(super) async fn observe<S: Store>(
    State(app): State<Arc<App<S>>>,
    req: Request,
    next: Next,
) -> Response {
    let start = Instant::now();
    let id = request_id(req.headers());
    // Routing has happened (this middleware wraps each route), so the matched
    // template is known; only the fallback has none.
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or("unmatched", MatchedPath::as_str)
        .to_owned();
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let span = info_span!("request", request_id = %id);

    let mut response = next.run(req).instrument(span.clone()).await;

    let elapsed = start.elapsed();
    let status = response.status();
    app.metrics
        .request(method.as_str(), &route, status.as_u16(), elapsed);
    span.in_scope(|| {
        if let Some(Report(detail)) = response.extensions().get::<Report>() {
            error!(status = status.as_u16(), error = %detail, "request failed");
        }
        info!(
            method = %method,
            path,
            route,
            status = status.as_u16(),
            duration_ms = elapsed.as_secs_f64() * 1000.0,
            "request"
        );
    });
    // The id was checked or generated to be a valid header value.
    if let Ok(value) = HeaderValue::from_str(&id) {
        response.headers_mut().insert(X_REQUEST_ID.clone(), value);
    }
    response
}

/// The request's `X-Request-Id` if it follows the spec's rule (1 to 128 of
/// `A-Z a-z 0-9 . _ -`), otherwise a new UUID. Anything else could forge or
/// garble log lines.
fn request_id(headers: &HeaderMap) -> String {
    headers
        .get(&X_REQUEST_ID)
        .map(HeaderValue::as_bytes)
        .filter(|id| is_sane(id))
        .map_or_else(
            || Uuid::new_v4().to_string(),
            |id| String::from_utf8_lossy(id).into_owned(),
        )
}

fn is_sane(id: &[u8]) -> bool {
    (1..=128).contains(&id.len())
        && id
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sane_request_ids_are_kept() {
        for id in ["abc", "req-123_x.y", &"A".repeat(128)] {
            let mut headers = HeaderMap::new();
            headers.insert(&X_REQUEST_ID, HeaderValue::from_str(id).unwrap());
            assert_eq!(request_id(&headers), id);
        }
    }

    #[test]
    fn other_request_ids_are_replaced() {
        for id in [
            &"A".repeat(129),
            "has space",
            "semi;colon",
            "quote\"",
            "slash/",
            "",
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(&X_REQUEST_ID, HeaderValue::from_str(id).unwrap());
            let got = request_id(&headers);
            assert_ne!(got, *id);
            assert!(is_sane(got.as_bytes()), "{got:?} follows the rule");
        }
        assert!(is_sane(request_id(&HeaderMap::new()).as_bytes()));
    }
}
