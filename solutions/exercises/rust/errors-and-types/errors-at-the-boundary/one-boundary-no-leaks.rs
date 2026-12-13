use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Order {
    pub id: u64,
    pub total_cents: u64,
}

/// The storage layer's error type. It belongs to another module: leave it as it is.
#[derive(Clone, Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no row in orders for id {0}")]
    NoRow(u64),
    #[error("timed out after {waited_ms} ms waiting for a pooled connection")]
    PoolTimeout { waited_ms: u64 },
    #[error("query failed: {detail} (sql: {sql})")]
    Query { sql: String, detail: String },
}

/// An in-memory stand-in for the order store. When `failure` is set, every
/// call returns it.
pub struct Store {
    pub orders: HashMap<u64, Order>,
    pub failure: Option<StoreError>,
}

impl Store {
    pub fn find(&self, id: u64) -> Result<Order, StoreError> {
        if let Some(e) = &self.failure {
            return Err(e.clone());
        }
        self.orders.get(&id).cloned().ok_or(StoreError::NoRow(id))
    }
}

/// The service's logging middleware looks for this in a response's
/// extensions and logs it once, inside the request's span. Only failures
/// that are the server's fault belong in it, with everything an operator
/// needs to find the cause.
#[derive(Clone, Debug)]
pub struct ErrorReport(pub String);

/// Every way a request to this service can fail, and the one place each
/// becomes a response.
#[derive(Debug)]
pub enum AppError {
    Store(StoreError),
    BadPath(PathRejection),
}

impl From<StoreError> for AppError {
    fn from(e: StoreError) -> Self {
        AppError::Store(e)
    }
}

impl From<PathRejection> for AppError {
    fn from(e: PathRejection) -> Self {
        AppError::BadPath(e)
    }
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            AppError::BadPath(r) => (r.status(), "bad_request", r.body_text()),
            AppError::Store(StoreError::NoRow(id)) => (
                StatusCode::NOT_FOUND,
                "not_found",
                format!("order {id} not found"),
            ),
            AppError::Store(StoreError::PoolTimeout { .. }) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "the order store is busy; try again shortly".to_string(),
            ),
            AppError::Store(StoreError::Query { .. }) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal error".to_string(),
            ),
        };
        let mut res = (status, Json(ErrorBody { code, message })).into_response();
        if status == StatusCode::SERVICE_UNAVAILABLE {
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        }
        if let AppError::Store(e) = &self
            && status.is_server_error()
        {
            res.extensions_mut().insert(ErrorReport(e.to_string()));
        }
        res
    }
}

async fn get_order(
    State(store): State<Arc<Store>>,
    path: Result<Path<u64>, PathRejection>,
) -> Result<Json<Order>, AppError> {
    let Path(id) = path?;
    Ok(Json(store.find(id)?))
}

pub fn app(store: Store) -> Router {
    Router::new()
        .route("/orders/{id}", get(get_order))
        .with_state(Arc::new(store))
}
