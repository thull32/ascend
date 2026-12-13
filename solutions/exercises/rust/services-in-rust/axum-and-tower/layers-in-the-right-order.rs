use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};

/// The id of the request being handled, as the `request_id` middleware chose it.
#[derive(Clone, Debug)]
pub struct RequestId(pub String);

#[derive(Clone, Default)]
pub struct AppState {
    next_id: Arc<AtomicU64>,
    log: Arc<Mutex<Vec<String>>>,
}

impl AppState {
    /// The access log so far, one line per request: `"<status> <path> <request id>"`.
    pub fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

/// Keeps a client's `x-request-id` or issues the next `req-N`, makes it
/// available to everything inside as a `RequestId` extension, and copies it
/// to the response.
async fn request_id(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let id = match req.headers().get("x-request-id") {
        Some(v) => v.to_str().unwrap_or("invalid").to_owned(),
        None => format!("req-{}", state.next_id.fetch_add(1, Ordering::Relaxed) + 1),
    };
    req.extensions_mut().insert(RequestId(id.clone()));
    let mut res = next.run(req).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        res.headers_mut().insert("x-request-id", value);
    }
    res
}

/// Writes one access-log line per request, with its request id.
async fn access_log(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let id = match req.extensions().get::<RequestId>() {
        Some(id) => id.0.clone(),
        None => "-".to_owned(),
    };
    let path = req.uri().path().to_owned();
    let res = next.run(req).await;
    let line = format!("{} {path} {id}", res.status().as_u16());
    state.log.lock().unwrap().push(line);
    res
}

/// Only requests with the bearer token get through.
async fn require_token(req: Request, next: Next) -> Response {
    match req.headers().get(header::AUTHORIZATION) {
        Some(v) if v == "Bearer alice-token" => next.run(req).await,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

async fn health() -> &'static str {
    "ok"
}

async fn whoami(Extension(RequestId(id)): Extension<RequestId>) -> String {
    format!("alice, in request {id}")
}

async fn order(Path(id): Path<u64>) -> String {
    format!("order {id}")
}

pub fn app(state: AppState) -> Router {
    // `route_layer`: authentication runs only when a private route matched,
    // so unknown paths are 404s and `/health` (merged below) stays public.
    let private = Router::new()
        .route("/whoami", get(whoami))
        .route("/orders/{id}", get(order))
        .route_layer(middleware::from_fn(require_token));
    // `Router::layer` wraps what is already there, so the last one added is
    // the outermost: request id, then access log, then the routes.
    Router::new()
        .route("/health", get(health))
        .merge(private)
        .layer(middleware::from_fn_with_state(state.clone(), access_log))
        .layer(middleware::from_fn_with_state(state.clone(), request_id))
        .with_state(state)
}
