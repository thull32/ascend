// aux: 200 orders with 3 lines each, loaded as 1 + N queries, as one join, and as two queries with ANY($1)
use std::time::{Duration, Instant};

use sqlx::postgres::PgPoolOptions;
use sqlx::{FromRow, PgPool};

#[derive(FromRow)]
pub struct Order {
    pub id: i64,
    pub total_cents: i64,
}

#[derive(FromRow)]
pub struct Line {
    pub order_id: i64,
    pub sku: String,
    pub quantity: i32,
}

const ORDERS: &str = "SELECT id, total_cents FROM orders WHERE customer_id = $1 ORDER BY id";

async fn n_plus_one(pool: &PgPool) -> sqlx::Result<usize> {
    let orders: Vec<Order> = sqlx::query_as(ORDERS).bind(1_i64).fetch_all(pool).await?;
    let mut n = 0;
    for o in &orders {
        let lines: Vec<Line> = sqlx::query_as(
            "SELECT order_id, sku, quantity FROM order_lines WHERE order_id = $1 ORDER BY id",
        )
        .bind(o.id)
        .fetch_all(pool)
        .await?;
        n += lines.len();
    }
    Ok(n)
}

async fn join(pool: &PgPool) -> sqlx::Result<usize> {
    let rows: Vec<(i64, i64, String, i32)> = sqlx::query_as(
        "SELECT o.id, o.total_cents, l.sku, l.quantity FROM orders o \
         JOIN order_lines l ON l.order_id = o.id WHERE o.customer_id = $1 ORDER BY o.id, l.id",
    )
    .bind(1_i64)
    .fetch_all(pool)
    .await?;
    Ok(rows.len())
}

async fn any(pool: &PgPool) -> sqlx::Result<usize> {
    let orders: Vec<Order> = sqlx::query_as(ORDERS).bind(1_i64).fetch_all(pool).await?;
    let ids: Vec<i64> = orders.iter().map(|o| o.id).collect();
    let lines: Vec<Line> = sqlx::query_as(
        "SELECT order_id, sku, quantity FROM order_lines WHERE order_id = ANY($1) ORDER BY order_id, id",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await?;
    Ok(lines.len())
}

#[tokio::main]
async fn main() -> sqlx::Result<()> {
    let url = std::env::var("LESSON_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ascend:ascend@localhost:5433/lesson_rust_db".into());
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    let mut best = [Duration::MAX; 3];
    for _ in 0..20 {
        for (i, label) in ["1 + N", "join", "ANY"].iter().enumerate() {
            let started = Instant::now();
            let lines = match *label {
                "1 + N" => n_plus_one(&pool).await?,
                "join" => join(&pool).await?,
                _ => any(&pool).await?,
            };
            assert_eq!(lines, 600);
            best[i] = best[i].min(started.elapsed());
        }
    }
    println!("1 + N (201 queries): {:>9.2?}", best[0]);
    println!("one join (1 query):  {:>9.2?}", best[1]);
    println!("ANY($1) (2 queries): {:>9.2?}", best[2]);
    let started = Instant::now();
    for _ in 0..1000 {
        sqlx::query("SELECT 1").execute(&pool).await?;
    }
    println!("one round trip:      {:>9.2?}", started.elapsed() / 1000);
    Ok(())
}
