//! Which field failed: serde_json alone, serde_path_to_error, and axum's `Json`.
use axum::body::Body;
use axum::http::Request;
use axum::routing::post;
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde::Deserialize;
use tower::ServiceExt;

#[derive(Debug, Deserialize)]
pub struct NewOrder {
    pub customer_id: u64,
    pub lines: Vec<Line>,
}

#[derive(Debug, Deserialize)]
pub struct Line {
    pub sku: String,
    pub quantity: u32,
}

async fn create(Json(order): Json<NewOrder>) -> String {
    format!("{} lines", order.lines.len())
}

#[tokio::main]
async fn main() {
    let body = r#"{"customer_id": 7, "lines": [
        {"sku": "AB-1", "quantity": 1},
        {"sku": "AB-2", "quantity": 2},
        {"sku": "AB-3", "quantity": -1}
    ]}"#;

    let plain = serde_json::from_str::<NewOrder>(body).unwrap_err();
    println!("serde_json:          {plain}");

    let de = &mut serde_json::Deserializer::from_str(body);
    let located = serde_path_to_error::deserialize::<_, NewOrder>(de).unwrap_err();
    println!(
        "serde_path_to_error: {} -> {}",
        located.path(),
        located.inner()
    );

    let app = Router::new().route("/orders", post(create));
    let req = Request::post("/orders")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let text = res.into_body().collect().await.unwrap().to_bytes();
    println!(
        "axum Json:           {status} {}",
        String::from_utf8_lossy(&text)
    );
}
