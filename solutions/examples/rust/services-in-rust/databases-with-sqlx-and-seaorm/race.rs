//! Check-then-insert against a single-statement upsert, under a double click.
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

/// Two round trips: another request can insert between them.
pub async fn enrol_check_then_insert(pool: &PgPool, user: i64, track: &str) -> sqlx::Result<()> {
    let (exists,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM enrolments WHERE user_id = $1 AND track = $2)",
    )
    .bind(user)
    .bind(track)
    .fetch_one(pool)
    .await?;
    if !exists {
        sqlx::query("INSERT INTO enrolments (user_id, track) VALUES ($1, $2)")
            .bind(user)
            .bind(track)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// One statement: the primary key decides.
pub async fn enrol(pool: &PgPool, user: i64, track: &str) -> sqlx::Result<bool> {
    let inserted = sqlx::query(
        "INSERT INTO enrolments (user_id, track) VALUES ($1, $2) \
         ON CONFLICT (user_id, track) DO NOTHING",
    )
    .bind(user)
    .bind(track)
    .execute(pool)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

#[tokio::main]
async fn main() -> sqlx::Result<()> {
    let url = std::env::var("LESSON_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ascend:ascend@localhost:5433/lesson_rust_db".into());
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await?;
    for upsert in [false, true] {
        sqlx::query("TRUNCATE enrolments").execute(&pool).await?;
        let mut failures = 0;
        let mut first_error = None;
        for user in 0..200 {
            // Two requests for the same enrolment at the same moment.
            let (a, b) = tokio::join!(
                tokio::spawn(click(pool.clone(), user, upsert)),
                tokio::spawn(click(pool.clone(), user, upsert)),
            );
            for r in [a.unwrap(), b.unwrap()] {
                if let Err(e) = r {
                    failures += 1;
                    first_error.get_or_insert(e.to_string());
                }
            }
        }
        let (rows,): (i64,) = sqlx::query_as("SELECT count(*) FROM enrolments")
            .fetch_one(&pool)
            .await?;
        let label = if upsert {
            "ON CONFLICT DO NOTHING"
        } else {
            "check, then insert"
        };
        println!("{label:<22} 400 requests, {failures} failed, {rows} rows");
        if let Some(e) = first_error {
            println!("  first failure: {e}");
        }
    }
    Ok(())
}

async fn click(pool: PgPool, user: i64, upsert: bool) -> sqlx::Result<()> {
    if upsert {
        enrol(&pool, user, "rust").await.map(|_| ())
    } else {
        enrol_check_then_insert(&pool, user, "rust").await
    }
}
