//! The first-month shape: every handler maps its own errors to HTTP.
use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde::Serialize;
use tower::ServiceExt;

#[derive(Clone, Serialize)]
pub struct Order {
    id: u64,
    total_cents: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no row for order {0}")]
    NoRow(u64),
    #[error("query failed: {detail} (sql: {sql})")]
    Query { sql: &'static str, detail: String },
}

pub struct Store {
    orders: HashMap<u64, Order>,
    down: bool,
}

impl Store {
    async fn find(&self, id: u64) -> Result<Order, StoreError> {
        if self.down {
            let e = StoreError::Query {
                sql: "SELECT id, total_cents FROM orders WHERE id = $1",
                detail: "connection to 10.0.4.7:5432 refused (user orders_rw)".into(),
            };
            tracing::error!("find failed: {e}");
            return Err(e);
        }
        self.orders.get(&id).cloned().ok_or(StoreError::NoRow(id))
    }
}

async fn get_order(
    State(store): State<Arc<Store>>,
    Path(id): Path<u64>,
) -> Result<Json<Order>, (StatusCode, String)> {
    let order = store.find(id).await.map_err(|e| {
        tracing::error!("get_order failed: {e}");
        (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    })?;
    Ok(Json(order))
}

async fn cancel_order(
    State(store): State<Arc<Store>>,
    Path(id): Path<u64>,
) -> Result<StatusCode, (StatusCode, String)> {
    match store.find(id).await {
        Ok(_) => Ok(StatusCode::NO_CONTENT),
        Err(StoreError::NoRow(_)) => Err((StatusCode::NOT_FOUND, "order not found".into())),
        Err(e) => {
            tracing::error!("cancel_order failed: {e}");
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "something went wrong".into(),
            ))
        }
    }
}

fn app(store: Store) -> Router {
    Router::new()
        .route("/orders/{id}", get(get_order))
        .route("/orders/{id}/cancel", post(cancel_order))
        .with_state(Arc::new(store))
}

async fn call(app: Router, method: &str, uri: &str) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let ctype = res.headers()["content-type"].to_str().unwrap().to_owned();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    println!(
        "{method} {uri} -> {status} [{ctype}] {}",
        String::from_utf8_lossy(&body)
    );
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_target(false)
        .with_writer(std::io::stdout)
        .init();
    let orders = HashMap::from([(
        1,
        Order {
            id: 1,
            total_cents: 2500,
        },
    )]);
    let up = app(Store {
        orders,
        down: false,
    });
    let down = app(Store {
        orders: HashMap::new(),
        down: true,
    });
    call(up.clone(), "GET", "/orders/7").await;
    call(up.clone(), "POST", "/orders/7/cancel").await;
    call(up, "GET", "/orders/abc").await;
    call(down, "GET", "/orders/1").await;
}
