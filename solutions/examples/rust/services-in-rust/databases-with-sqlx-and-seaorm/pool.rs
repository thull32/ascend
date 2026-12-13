//! A starved pool: two connections, held across a slow await by two requests,
//! and a third request that waits for one.
use std::time::{Duration, Instant};

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

/// Holds a pooled connection while it waits on something slow (an HTTP call
/// to a payment provider, say), then runs one query.
async fn slow_request(pool: PgPool, name: &str, started: Instant) {
    let result = async {
        let mut conn = pool.acquire().await?;
        sqlx::query("SELECT 1").execute(&mut *conn).await?;
        tokio::time::sleep(Duration::from_millis(1500)).await; // the slow call
        sqlx::query("SELECT 1").execute(&mut *conn).await?;
        Ok::<_, sqlx::Error>(())
    }
    .await;
    println!(
        "{name:<9} after {:>5} ms: {result:?}",
        started.elapsed().as_millis()
    );
}

async fn fast_request(pool: PgPool, name: &str, started: Instant) {
    let result = sqlx::query("SELECT 1").execute(&pool).await.map(|_| ());
    println!(
        "{name:<9} after {:>5} ms: {result:?}",
        started.elapsed().as_millis()
    );
}

#[tokio::main]
async fn main() -> sqlx::Result<()> {
    let url = std::env::var("LESSON_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ascend:ascend@localhost:5433/lesson_rust_db".into());
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_millis(500))
        .connect(&url)
        .await?;
    let started = Instant::now();
    let a = tokio::spawn(slow_request(pool.clone(), "slow A", started));
    let b = tokio::spawn(slow_request(pool.clone(), "slow B", started));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let c = tokio::spawn(fast_request(pool.clone(), "fast C", started));
    let _ = tokio::join!(a, b, c);
    Ok(())
}
