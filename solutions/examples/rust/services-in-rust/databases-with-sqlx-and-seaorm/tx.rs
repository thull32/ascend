//! A transaction that is dropped before `commit` rolls back: on `?`, on a
//! panic, and when the future running it is cancelled.
use std::time::Duration;

use sqlx::PgPool;

#[derive(Debug)]
pub enum TransferError {
    UnknownAccount(String),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for TransferError {
    fn from(e: sqlx::Error) -> Self {
        TransferError::Db(e)
    }
}

pub async fn transfer(
    pool: &PgPool,
    from: &str,
    to: &str,
    cents: i64,
) -> Result<(), TransferError> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE accounts SET balance_cents = balance_cents - $2 WHERE id = $1")
        .bind(from)
        .bind(cents)
        .execute(&mut *tx)
        .await?;
    let credited =
        sqlx::query("UPDATE accounts SET balance_cents = balance_cents + $2 WHERE id = $1")
            .bind(to)
            .bind(cents)
            .execute(&mut *tx)
            .await?;
    if credited.rows_affected() == 0 {
        return Err(TransferError::UnknownAccount(to.into())); // tx dropped: rolled back
    }
    tx.commit().await?;
    Ok(())
}

/// The same debit, then a slow fraud check before the credit, inside the
/// transaction: the connection (and the row lock) are held while it waits.
pub async fn checked_transfer(pool: &PgPool, from: &str, to: &str, cents: i64) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE accounts SET balance_cents = balance_cents - $2 WHERE id = $1")
        .bind(from)
        .bind(cents)
        .execute(&mut *tx)
        .await?;
    println!("  debited {from} inside the transaction; calling the fraud service");
    tokio::time::sleep(Duration::from_millis(500)).await;
    sqlx::query("UPDATE accounts SET balance_cents = balance_cents + $2 WHERE id = $1")
        .bind(to)
        .bind(cents)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

async fn balances(pool: &PgPool) -> sqlx::Result<Vec<(String, i64)>> {
    sqlx::query_as("SELECT id, balance_cents FROM accounts ORDER BY id")
        .fetch_all(pool)
        .await
}

#[tokio::main]
async fn main() -> sqlx::Result<()> {
    let url = std::env::var("LESSON_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ascend:ascend@localhost:5433/lesson_rust_db".into());
    let pool = PgPool::connect(&url).await?;
    sqlx::query("UPDATE accounts SET balance_cents = CASE id WHEN 'alice' THEN 5000 ELSE 1000 END")
        .execute(&pool)
        .await?;
    println!("start:                 {:?}", balances(&pool).await?);

    let r = transfer(&pool, "alice", "bob", 1500).await;
    println!("alice -> bob 1500:     {r:?} {:?}", balances(&pool).await?);

    let r = transfer(&pool, "alice", "carol", 1500).await;
    println!("alice -> carol 1500:   {r:?} {:?}", balances(&pool).await?);

    let r = transfer(&pool, "bob", "alice", 9000).await;
    let r = r.map_err(|e| match e {
        TransferError::Db(sqlx::Error::Database(db)) => format!("database: {}", db.message()),
        other => format!("{other:?}"),
    });
    println!("bob -> alice 9000:     {r:?} {:?}", balances(&pool).await?);

    // The request's 200 ms deadline cancels the transfer part-way: the
    // future is dropped while the transaction is open.
    let deadline = Duration::from_millis(200);
    let r = tokio::time::timeout(deadline, checked_transfer(&pool, "alice", "bob", 100)).await;
    println!(
        "cancelled at 200 ms:   {:?} {:?}",
        r.map(|_| ()),
        balances(&pool).await?
    );
    Ok(())
}
