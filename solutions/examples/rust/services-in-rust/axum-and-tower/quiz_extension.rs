//! Quiz: configuration and a pool passed as extensions.
use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::routing::get;
use axum::{Extension, Json, Router};
use serde::Serialize;

#[derive(Clone)]
pub struct PgPool;

pub struct Config {
    pub region: String,
}

pub struct CurrentUser(String);

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = StatusCode;

    async fn from_request_parts(_: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(CurrentUser("alice".into()))
    }
}

#[derive(Serialize)]
pub struct Report {
    region: String,
    user: String,
}

async fn report(
    Extension(_db): Extension<PgPool>,
    Extension(config): Extension<Arc<Config>>,
    CurrentUser(user): CurrentUser,
) -> Json<Report> {
    let region = config.region.clone();
    Json(Report { region, user })
}

pub fn app(pool: PgPool, config: Config) -> Router {
    Router::new()
        .route("/report", get(report))
        .layer(Extension(pool))
        .layer(Extension(Arc::new(config)))
}

fn main() {
    let config = Config {
        region: "eu-west-1".into(),
    };
    let _ = app(PgPool, config);
}
