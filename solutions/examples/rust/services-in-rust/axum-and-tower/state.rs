//! Sub-state with `FromRef`: a handler asks for the part of the state it uses.
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{FromRef, State};
use axum::http::Request;
use axum::routing::get;
use http_body_util::BodyExt;
use tower::ServiceExt;

pub struct Config {
    pub region: String,
}

/// Stands in for a pool handle such as `PgPool` or `DatabaseConnection`:
/// a pointer to shared internals, so a clone is a reference-count bump.
#[derive(Clone)]
pub struct Db(Arc<String>);

#[derive(Clone, FromRef)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: Db,
}

async fn region(State(config): State<Arc<Config>>) -> String {
    config.region.clone()
}

async fn database(State(db): State<Db>) -> String {
    db.0.to_string()
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/region", get(region))
        .route("/database", get(database))
        .with_state(state)
}

#[tokio::main]
async fn main() {
    let state = AppState {
        config: Arc::new(Config {
            region: "eu-west-1".into(),
        }),
        db: Db(Arc::new("postgres pool (20 connections)".into())),
    };
    let app = app(state);
    for uri in ["/region", "/database"] {
        let req = Request::get(uri).body(Body::empty()).unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        println!("GET {uri} -> {}", String::from_utf8_lossy(&body));
    }
}
