use axum::Json;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;

#[derive(Debug, Deserialize)]
pub struct Event {
    pub kind: String,
}

/// Accepts an event for asynchronous processing, or says "not now".
async fn ingest(State(queue): State<mpsc::Sender<Event>>, Json(event): Json<Event>) -> Response {
    match queue.try_send(event) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(TrySendError::Full(_)) => {
            let mut res = StatusCode::SERVICE_UNAVAILABLE.into_response();
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            res
        }
        // The worker has stopped: we are shutting down.
        Err(TrySendError::Closed(_)) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

#[tokio::main]
async fn main() {
    let (queue, _worker_inbox) = mpsc::channel::<Event>(2); // tiny, to see it fill
    for n in 1..=3 {
        let event = Event { kind: format!("signup-{n}") };
        let res = ingest(State(queue.clone()), Json(event)).await;
        println!("event {n}: {} {:?}", res.status(), res.headers().get(header::RETRY_AFTER));
    }
}
