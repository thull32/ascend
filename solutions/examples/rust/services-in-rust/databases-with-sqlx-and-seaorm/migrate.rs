// aux: sqlx's migrator at boot: applies, then refuses a migration edited after it shipped
use std::path::Path;

use sqlx::PgPool;
use sqlx::migrate::Migrator;

async fn boot(pool: &PgPool, dir: &Path) -> Result<(), sqlx::migrate::MigrateError> {
    // Takes a Postgres advisory lock for the run, so replicas booting
    // together apply each migration once.
    let migrator = Migrator::new(dir).await?;
    migrator.run(pool).await
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("LESSON_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ascend:ascend@localhost:5433/lesson_rust_db".into());
    let pool = PgPool::connect(&url).await?;
    sqlx::raw_sql("DROP TABLE IF EXISTS _sqlx_migrations, coupons")
        .execute(&pool)
        .await?;

    let dir = Path::new("lesson-migrations").to_path_buf();
    std::fs::create_dir_all(&dir)?;
    let first = dir.join("20261213090000_coupons.sql");
    std::fs::write(&first, "CREATE TABLE coupons (code text PRIMARY KEY);\n")?;
    println!("first boot:  {:?}", boot(&pool, &dir).await);
    println!("second boot: {:?}", boot(&pool, &dir).await);

    // Someone "fixes" the shipped migration instead of adding a new one.
    std::fs::write(
        &first,
        "CREATE TABLE coupons (code text PRIMARY KEY, percent int);\n",
    )?;
    match boot(&pool, &dir).await {
        Ok(()) => println!("after edit:  Ok"),
        Err(e) => println!("after edit:  error: {e}"),
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
