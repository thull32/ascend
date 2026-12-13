//! Which middleware sees the request first: `Router::layer` against
//! `ServiceBuilder`, `layer` against `route_layer`, and request ids.
use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower::{ServiceBuilder, ServiceExt};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};

async fn a(req: Request, next: Next) -> Response {
    println!("  a: request");
    let res = next.run(req).await;
    println!("  a: response");
    res
}

async fn b(req: Request, next: Next) -> Response {
    println!("  b: request");
    let res = next.run(req).await;
    println!("  b: response");
    res
}

async fn c(req: Request, next: Next) -> Response {
    println!("  c: request");
    let res = next.run(req).await;
    println!("  c: response");
    res
}

async fn handler() -> &'static str {
    println!("  handler");
    "ok"
}

async fn require_token(req: Request, next: Next) -> Response {
    if req.headers().contains_key("authorization") {
        next.run(req).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

async fn status(app: Router, uri: &str) -> StatusCode {
    let req = Request::get(uri).body(Body::empty()).unwrap();
    app.oneshot(req).await.unwrap().status()
}

async fn request_id(app: Router) -> Option<String> {
    let req = Request::get("/").body(Body::empty()).unwrap();
    let res = app.oneshot(req).await.unwrap();
    let id = res.headers().get("x-request-id")?;
    Some(id.to_str().unwrap().to_owned())
}

#[tokio::main]
async fn main() {
    let route = || Router::new().route("/", get(handler));

    println!("Router::layer(a).layer(b).layer(c):");
    let app = route()
        .layer(middleware::from_fn(a))
        .layer(middleware::from_fn(b))
        .layer(middleware::from_fn(c));
    status(app, "/").await;

    println!("ServiceBuilder::new().layer(a).layer(b).layer(c):");
    let app = route().layer(
        ServiceBuilder::new()
            .layer(middleware::from_fn(a))
            .layer(middleware::from_fn(b))
            .layer(middleware::from_fn(c)),
    );
    status(app, "/").await;

    let layered = route().layer(middleware::from_fn(require_token));
    let route_layered = route().route_layer(middleware::from_fn(require_token));
    println!(
        "GET /nope with layer:       {}",
        status(layered, "/nope").await
    );
    println!(
        "GET /nope with route_layer: {}",
        status(route_layered, "/nope").await
    );

    let set_then_propagate = route()
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid));
    let propagate_then_set = route()
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(PropagateRequestIdLayer::x_request_id());
    println!(
        "x-request-id, Set outside Propagate: {:?}",
        request_id(set_then_propagate).await
    );
    println!(
        "x-request-id, Propagate outside Set: {:?}",
        request_id(propagate_then_set).await
    );
}
