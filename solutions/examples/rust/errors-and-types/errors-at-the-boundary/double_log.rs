// aux: the log lines one 500 produces under a TraceLayer like app.rs, shown as a transcript
//! How many ERROR lines one 500 produces under a TraceLayer configured like
//! this app's `crates/api/src/app.rs`, when `into_response` also logs.
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower::ServiceExt;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

struct ApiError(String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        tracing::error!(error = %self.0, "internal error");
        (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
    }
}

async fn handler() -> Result<&'static str, ApiError> {
    Err(ApiError("pool timed out after 30s".into()))
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(std::io::stdout)
        .init();
    let app = Router::new().route("/boom", get(handler)).layer(
        TraceLayer::new_for_http()
            .make_span_with(|req: &Request<Body>| {
                tracing::info_span!("request", method = %req.method(), uri = %req.uri().path())
            })
            .on_response(DefaultOnResponse::new().level(Level::INFO)),
    );
    let req = Request::get("/boom").body(Body::empty()).unwrap();
    let res = app.oneshot(req).await.unwrap();
    println!("status: {}", res.status());
}
