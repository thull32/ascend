use std::error::Error;

use tracing::instrument;

#[derive(Debug, thiserror::Error)]
#[error("connection refused")]
pub struct StoreError;

#[derive(Debug, thiserror::Error)]
#[error("loading order {id}")]
pub struct OrderError {
    id: u64,
    #[source]
    source: StoreError,
}

// The habit: `err` on every layer.
#[instrument(err)]
async fn fetch_row(id: u64) -> Result<String, StoreError> {
    Err(StoreError)
}

#[instrument(err)]
async fn load_order(id: u64) -> Result<String, OrderError> {
    fetch_row(id)
        .await
        .map_err(|source| OrderError { id, source })
}

#[instrument(err)]
async fn get_order(id: u64) -> Result<String, OrderError> {
    load_order(id).await
}

// Reviewed: inner layers add context and propagate; one place reports.
async fn fetch_row_quiet(_id: u64) -> Result<String, StoreError> {
    Err(StoreError)
}

async fn load_order_quiet(id: u64) -> Result<String, OrderError> {
    fetch_row_quiet(id)
        .await
        .map_err(|source| OrderError { id, source })
}

/// `Display` of each error in the `source()` chain, outermost first.
fn chain(e: &(dyn Error + 'static)) -> String {
    std::iter::successors(Some(e), |&e| e.source())
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join(": ")
}

#[instrument]
async fn get_order_reviewed(id: u64) -> Option<String> {
    match load_order_quiet(id).await {
        Ok(order) => Some(order),
        Err(e) => {
            tracing::error!(error.chain = chain(&e), "request failed");
            None
        }
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .without_time()
        .with_target(false)
        .with_ansi(false)
        .init();
    println!("-- #[instrument(err)] on every layer");
    let _ = get_order(7).await;
    println!("-- reported once, at the boundary");
    let _ = get_order_reviewed(7).await;
}
