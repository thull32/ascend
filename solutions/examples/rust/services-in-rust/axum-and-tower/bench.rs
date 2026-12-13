// aux: the per-request cost of a router, three from_fn layers and three tower-http layers, through oneshot
use std::hint::black_box;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use tower::{ServiceBuilder, ServiceExt};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::timeout::TimeoutLayer;

async fn handler() -> &'static str {
    "ok"
}

async fn pass(req: Request, next: Next) -> Response {
    next.run(req).await
}

async fn per_request(app: &Router, n: u32) -> Duration {
    let started = Instant::now();
    for _ in 0..n {
        let req = Request::get("/orders/7").body(Body::empty()).unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        black_box(res);
    }
    started.elapsed() / n
}

async fn best_of(label: &str, app: Router) {
    let mut best = Duration::MAX;
    for _ in 0..7 {
        best = best.min(per_request(&app, 200_000).await);
    }
    println!("{label:<44} {best:>10.2?}");
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let route = || Router::new().route("/orders/{id}", get(handler));
    best_of("router + handler", route()).await;
    best_of(
        "+ 3 from_fn layers",
        route()
            .layer(middleware::from_fn(pass))
            .layer(middleware::from_fn(pass))
            .layer(middleware::from_fn(pass)),
    )
    .await;
    best_of(
        "+ set and propagate a request id (UUID v4)",
        route().layer(
            ServiceBuilder::new()
                .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
                .layer(PropagateRequestIdLayer::x_request_id()),
        ),
    )
    .await;
    best_of(
        "+ a 30 s timeout",
        route().layer(TimeoutLayer::with_status_code(
            StatusCode::SERVICE_UNAVAILABLE,
            Duration::from_secs(30),
        )),
    )
    .await;
}
