use axum::Router;
use axum::body::Body;
use axum::extract::Path;
use axum::http::Request;
use axum::routing::get;
use tower::ServiceExt;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::trace::TraceLayer;

async fn get_order(Path(id): Path<u64>) -> &'static str {
    tracing::info!(order_id = id, "order loaded");
    "ok"
}

async fn boom() -> &'static str {
    let batch: Vec<u64> = Vec::new();
    tracing::info!(size = batch[0], "never reached");
    "unreachable"
}

fn app() -> Router {
    Router::new()
        .route("/orders/{id}", get(get_order))
        .route("/boom", get(boom))
        .layer(
            TraceLayer::new_for_http().make_span_with(|req: &Request<Body>| {
                let request_id = req
                    .headers()
                    .get("x-request-id")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("-");
                tracing::info_span!("request", method = %req.method(), uri = %req.uri().path(), request_id)
            }),
        )
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
}

/// Panics become one structured ERROR event, inside whatever span was current.
fn report_panics_through_tracing() {
    std::panic::set_hook(Box::new(|info| {
        let message = info.payload_as_str().unwrap_or("non-string panic payload");
        let location = info.location().map(|l| l.to_string()).unwrap_or_default();
        tracing::error!(panic.message = message, panic.location = location, "panic");
    }));
}

#[tokio::main]
async fn main() {
    // The shape of this app's production subscriber (crates/api/src/telemetry.rs).
    tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(false)
        .flatten_event(true)
        .without_time()
        .init();
    report_panics_through_tracing();

    let req = Request::get("/orders/7").body(Body::empty()).unwrap();
    let res = app().oneshot(req).await.unwrap();
    println!("x-request-id: {:?}", res.headers()["x-request-id"]);

    let req = Request::get("/boom").body(Body::empty()).unwrap();
    let crashed = tokio::spawn(app().oneshot(req)).await;
    println!("task panicked: {}", crashed.is_err_and(|e| e.is_panic()));
}
