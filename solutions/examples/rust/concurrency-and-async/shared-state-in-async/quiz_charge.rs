use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct Charge {
    account: u64,
    cents: u64,
}

#[derive(Serialize)]
pub struct Receipt {
    id: String,
}

pub struct ApiError;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        StatusCode::CONFLICT.into_response()
    }
}

#[derive(Default)]
pub struct Ledger {
    reserved: u64,
}

impl Ledger {
    fn reserve(&mut self, _account: u64, cents: u64) -> Result<(), ApiError> {
        self.reserved += cents;
        Ok(())
    }
    fn commit(&mut self, _account: u64, cents: u64) {
        self.reserved -= cents;
    }
}

pub struct Payments;

impl Payments {
    async fn charge(&self, req: &Charge) -> Result<Receipt, ApiError> {
        Ok(Receipt {
            id: format!("rcpt-{}-{}", req.account, req.cents),
        })
    }
}

#[derive(Clone)]
pub struct AppState {
    ledger: Arc<tokio::sync::Mutex<Ledger>>,
    payments: Arc<Payments>,
}

async fn charge(State(app): State<AppState>, Json(req): Json<Charge>) -> Result<Json<Receipt>, ApiError> {
    let mut ledger = app.ledger.lock().await; // tokio::sync::Mutex<Ledger>
    ledger.reserve(req.account, req.cents)?;
    let receipt = app.payments.charge(&req).await?; // HTTP call, ~300 ms
    ledger.commit(req.account, req.cents);
    Ok(Json(receipt))
}

fn main() {
    let state = AppState {
        ledger: Arc::default(),
        payments: Arc::new(Payments),
    };
    let _app: Router = Router::new().route("/charge", post(charge)).with_state(state);
}
