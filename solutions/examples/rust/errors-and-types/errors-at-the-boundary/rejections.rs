//! What axum's own extractors answer before your handler runs, and the wrapper
//! that brings their rejections into your error type.
use axum::body::Body;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Query, Request};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use tower::ServiceExt;

#[derive(Deserialize)]
struct NewOrder {
    sku: String,
    quantity: u32,
}

#[derive(Deserialize)]
struct Page {
    limit: Option<u32>,
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'a str,
    message: &'a str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            code: self.code,
            message: &self.message,
        };
        (self.status, Json(body)).into_response()
    }
}

impl From<JsonRejection> for ApiError {
    fn from(r: JsonRejection) -> Self {
        // Keep axum's status: 400 syntax, 415 content type, 422 shape, 413 size.
        let code = match r.status() {
            StatusCode::UNPROCESSABLE_ENTITY => "validation_error",
            StatusCode::UNSUPPORTED_MEDIA_TYPE => "unsupported_media_type",
            StatusCode::PAYLOAD_TOO_LARGE => "payload_too_large",
            _ => "bad_request",
        };
        ApiError {
            status: r.status(),
            code,
            message: r.body_text(),
        }
    }
}

impl From<QueryRejection> for ApiError {
    fn from(r: QueryRejection) -> Self {
        ApiError {
            status: r.status(),
            code: "bad_request",
            message: r.body_text(),
        }
    }
}

/// `Json<T>`, but its rejection is an `ApiError`.
pub struct AppJson<T>(pub T);

impl<S, T> FromRequest<S> for AppJson<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<T>::from_request(req, state).await?;
        Ok(AppJson(value))
    }
}

/// `Query<T>`, with the same treatment.
pub struct AppQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for AppQuery<T>
where
    Query<T>: FromRequestParts<S, Rejection = QueryRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Query(value) = Query::<T>::from_request_parts(parts, state).await?;
        Ok(AppQuery(value))
    }
}

async fn create_plain(Json(o): Json<NewOrder>) -> String {
    format!("{} x{}", o.sku, o.quantity)
}

async fn list_plain(Query(p): Query<Page>) -> String {
    format!("limit {:?}", p.limit)
}

async fn create(AppJson(o): AppJson<NewOrder>) -> String {
    format!("{} x{}", o.sku, o.quantity)
}

async fn list(AppQuery(p): AppQuery<Page>) -> String {
    format!("limit {:?}", p.limit)
}

async fn call(app: &Router, uri: &str, content_type: &str, body: &'static str) {
    let method = if body.is_empty() { "GET" } else { "POST" };
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    println!(
        "{method} {uri} {body} -> {status} {}",
        String::from_utf8_lossy(&bytes)
    );
}

async fn run(label: &str, app: Router) {
    println!("{label}");
    let json = "application/json";
    call(&app, "/orders", json, r#"{"sku": "A-1""#).await;
    call(&app, "/orders", json, r#"{"sku": "A-1", "quantity": -2}"#).await;
    call(
        &app,
        "/orders",
        "text/plain",
        r#"{"sku": "A-1", "quantity": 2}"#,
    )
    .await;
    call(&app, "/orders?limit=ten", json, "").await;
}

#[tokio::main]
async fn main() {
    let plain = Router::new()
        .route("/orders", post(create_plain))
        .route("/orders", get(list_plain));
    let wrapped = Router::new()
        .route("/orders", post(create))
        .route("/orders", get(list));
    run("axum's extractors:", plain).await;
    run("wrapped:", wrapped).await;
}
