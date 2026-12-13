//! Responses are values: tuples of parts, `Json`, and your own types.
use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::Path;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Serialize;
use tower::ServiceExt;

#[derive(Serialize)]
struct Order {
    id: u64,
    total_cents: u64,
}

// Status, then headers, then the body: each element adds to the response.
async fn create() -> (
    StatusCode,
    [(header::HeaderName, &'static str); 1],
    Json<Order>,
) {
    let order = Order {
        id: 7,
        total_cents: 2500,
    };
    (
        StatusCode::CREATED,
        [(header::LOCATION, "/orders/7")],
        Json(order),
    )
}

/// A CSV export: a type of your own that knows how to become a response.
struct Csv(Vec<Order>);

impl IntoResponse for Csv {
    fn into_response(self) -> Response {
        let mut body = String::from("id,total_cents\n");
        for o in &self.0 {
            body.push_str(&format!("{},{}\n", o.id, o.total_cents));
        }
        ([(header::CONTENT_TYPE, "text/csv")], body).into_response()
    }
}

async fn export(Path(customer): Path<u64>) -> Csv {
    Csv(vec![Order {
        id: customer * 100,
        total_cents: 2500,
    }])
}

fn show(headers: &HeaderMap) -> String {
    let mut names: Vec<String> = headers
        .iter()
        .map(|(k, v)| format!("{k}: {}", v.to_str().unwrap()))
        .collect();
    names.sort();
    names.join(", ")
}

#[tokio::main]
async fn main() {
    let app = Router::new()
        .route("/orders", post(create))
        .route("/customers/{id}/orders.csv", get(export));
    for (method, uri) in [("POST", "/orders"), ("GET", "/customers/3/orders.csv")] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        println!(
            "{method} {uri} -> {} [{}]",
            res.status(),
            show(res.headers())
        );
    }
}
