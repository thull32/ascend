//! The first-month port of a SQLAlchemy repository: SQL built with format!,
//! and the lines fetched order by order.
use sqlx::{AssertSqlSafe, FromRow, PgPool};

#[derive(Debug, FromRow)]
pub struct Order {
    pub id: i64,
    pub total_cents: i64,
}

#[derive(Debug, FromRow)]
pub struct Line {
    pub sku: String,
    pub quantity: i32,
}

pub async fn order_history(pool: &PgPool, email: &str) -> sqlx::Result<Vec<(Order, Vec<Line>)>> {
    let sql = format!(
        "SELECT o.id, o.total_cents FROM orders o JOIN customers c ON c.id = o.customer_id \
         WHERE c.email = '{email}' ORDER BY o.id"
    );
    let orders: Vec<Order> = sqlx::query_as(AssertSqlSafe(sql)).fetch_all(pool).await?;
    let mut history = Vec::new();
    for order in orders {
        let lines: Vec<Line> =
            sqlx::query_as("SELECT sku, quantity FROM order_lines WHERE order_id = $1 ORDER BY id")
                .bind(order.id)
                .fetch_all(pool)
                .await?;
        history.push((order, lines));
    }
    Ok(history)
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
