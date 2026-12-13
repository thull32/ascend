use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Order {
    pub id: u64,
    pub sku: String,
    pub quantity: u32,
}

#[derive(Deserialize)]
pub struct NewOrder {
    pub sku: String,
    pub quantity: u32,
}

#[derive(Default)]
pub struct Store {
    orders: Mutex<HashMap<u64, Order>>,
}

async fn create(
    State(store): State<Arc<Store>>,
    Json(new): Json<NewOrder>,
) -> Result<(StatusCode, Json<Order>), StatusCode> {
    if new.quantity == 0 {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let mut orders = store
        .orders
        .lock()
        .expect("no panics while holding the lock");
    let order = Order {
        id: orders.len() as u64 + 1,
        sku: new.sku,
        quantity: new.quantity,
    };
    orders.insert(order.id, order.clone());
    Ok((StatusCode::CREATED, Json(order)))
}

async fn fetch(
    State(store): State<Arc<Store>>,
    Path(id): Path<u64>,
) -> Result<Json<Order>, StatusCode> {
    let orders = store
        .orders
        .lock()
        .expect("no panics while holding the lock");
    orders
        .get(&id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

pub fn app(store: Arc<Store>) -> Router {
    Router::new()
        .route("/orders", post(create))
        .route("/orders/{id}", get(fetch))
        .with_state(store)
}

fn main() {}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, header};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    /// Sends one request through the router, no socket involved.
    async fn send(app: Router, req: Request<Body>) -> (StatusCode, Value) {
        let res = app.oneshot(req).await.expect("the router is infallible");
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, body)
    }

    fn post_json(uri: &str, body: Value) -> Request<Body> {
        Request::post(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn a_created_order_can_be_fetched() {
        let app = app(Arc::default());
        let (status, created) = send(
            app.clone(),
            post_json("/orders", json!({"sku": "A-1", "quantity": 2})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "body: {created}");
        let id = created["id"].as_u64().expect("an id");

        let req = Request::get(format!("/orders/{id}"))
            .body(Body::empty())
            .unwrap();
        let (status, fetched) = send(app, req).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(fetched, json!({"id": id, "sku": "A-1", "quantity": 2}));
    }

    #[tokio::test]
    async fn a_zero_quantity_is_rejected() {
        let req = post_json("/orders", json!({"sku": "A-1", "quantity": 0}));
        let (status, _) = send(app(Arc::default()), req).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
