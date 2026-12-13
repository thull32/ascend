//! Quiz: a body that is not JSON never reaches the handler.
use axum::body::Body;
use axum::http::{Request, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use tower::ServiceExt;

#[derive(Deserialize)]
struct NewOrder {
    sku: String,
}

#[derive(Serialize)]
struct Order {
    sku: String,
}

#[derive(Debug, thiserror::Error)]
#[error("out of stock")]
struct OutOfStock;

struct ApiError(OutOfStock);

impl From<OutOfStock> for ApiError {
    fn from(e: OutOfStock) -> Self {
        ApiError(e)
    }
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            code: "out_of_stock",
            message: self.0.to_string(),
        };
        (axum::http::StatusCode::CONFLICT, Json(body)).into_response()
    }
}

mod orders {
    pub fn create(input: super::NewOrder) -> Result<super::Order, super::OutOfStock> {
        Ok(super::Order { sku: input.sku })
    }
}

async fn create(Json(input): Json<NewOrder>) -> Result<Json<Order>, ApiError> {
    let order = orders::create(input)?;
    Ok(Json(order))
}

#[tokio::main]
async fn main() {
    let app = Router::new().route("/orders", post(create));
    let req = Request::post("/orders")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("sku=A-1"))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let ctype = res.headers()[header::CONTENT_TYPE].clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    println!("{status} {ctype:?} {}", String::from_utf8_lossy(&body));
}
