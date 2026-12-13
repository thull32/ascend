//! The same query as a Rust team writes it: bound parameters, and two
//! statements whatever the number of orders.
use std::collections::HashMap;

use sqlx::{FromRow, PgPool};

#[derive(Debug, FromRow)]
pub struct Order {
    pub id: i64,
    pub total_cents: i64,
}

#[derive(Debug, FromRow)]
pub struct Line {
    pub order_id: i64,
    pub sku: String,
    pub quantity: i32,
}

pub async fn order_history(pool: &PgPool, email: &str) -> sqlx::Result<Vec<(Order, Vec<Line>)>> {
    let orders: Vec<Order> = sqlx::query_as(
        "SELECT o.id, o.total_cents FROM orders o JOIN customers c ON c.id = o.customer_id \
         WHERE c.email = $1 ORDER BY o.id",
    )
    .bind(email)
    .fetch_all(pool)
    .await?;
    let ids: Vec<i64> = orders.iter().map(|o| o.id).collect();
    let lines: Vec<Line> = sqlx::query_as(
        "SELECT order_id, sku, quantity FROM order_lines WHERE order_id = ANY($1) ORDER BY order_id, id",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await?;
    let mut by_order: HashMap<i64, Vec<Line>> = HashMap::new();
    for line in lines {
        by_order.entry(line.order_id).or_default().push(line);
    }
    Ok(orders
        .into_iter()
        .map(|o| {
            let lines = by_order.remove(&o.id).unwrap_or_default();
            (o, lines)
        })
        .collect())
}

#[tokio::main]
async fn main() -> sqlx::Result<()> {
    let url = std::env::var("LESSON_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ascend:ascend@localhost:5433/lesson_rust_db".into());
    let pool = PgPool::connect(&url).await?;
    for email in ["grace@example.com", "nobody@example.com' OR '1'='1"] {
        let history = order_history(&pool, email).await?;
        let lines: usize = history.iter().map(|(_, l)| l.len()).sum();
        println!("{email}: {} orders, {lines} lines", history.len());
    }
    Ok(())
}
