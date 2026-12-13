// aux: creates and fills the lesson's tables in lesson_rust_db (200 orders of 3 lines for one customer)
use sqlx::postgres::PgPoolOptions;

#[tokio::main]
async fn main() -> sqlx::Result<()> {
    let url = std::env::var("LESSON_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ascend:ascend@localhost:5433/lesson_rust_db".into());
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await?;
    sqlx::raw_sql(
        "DROP TABLE IF EXISTS order_lines, orders, customers, enrolments, accounts;
         CREATE TABLE customers (id bigserial PRIMARY KEY, email text NOT NULL UNIQUE);
         CREATE TABLE orders (
             id bigserial PRIMARY KEY,
             customer_id bigint NOT NULL REFERENCES customers(id),
             total_cents bigint NOT NULL
         );
         CREATE TABLE order_lines (
             id bigserial PRIMARY KEY,
             order_id bigint NOT NULL REFERENCES orders(id),
             sku text NOT NULL,
             quantity int NOT NULL
         );
         CREATE INDEX ON orders (customer_id);
         CREATE INDEX ON order_lines (order_id);
         CREATE TABLE enrolments (user_id bigint NOT NULL, track text NOT NULL, PRIMARY KEY (user_id, track));
         CREATE TABLE accounts (id text PRIMARY KEY, balance_cents bigint NOT NULL CHECK (balance_cents >= 0));
         INSERT INTO customers (email) VALUES ('ada@example.com'), ('grace@example.com');
         INSERT INTO orders (customer_id, total_cents)
             SELECT 1, 1000 + g FROM generate_series(1, 200) g;
         INSERT INTO orders (customer_id, total_cents) VALUES (2, 4200);
         INSERT INTO order_lines (order_id, sku, quantity)
             SELECT o.id, 'SKU-' || o.id || '-' || n, n FROM orders o, generate_series(1, 3) n;
         INSERT INTO accounts VALUES ('alice', 5000), ('bob', 1000);",
    )
    .execute(&pool)
    .await?;
    let (orders,): (i64,) = sqlx::query_as("SELECT count(*) FROM orders")
        .fetch_one(&pool)
        .await?;
    println!("seeded {orders} orders");
    Ok(())
}
