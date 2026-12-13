//! The order-history page and track enrolment, written against a small
//! `Store` trait so the queries they make can be counted.
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: u64,
    pub customer: u64,
    pub total_cents: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub order_id: u64,
    pub sku: String,
    pub quantity: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbError {
    /// The insert hit a unique constraint (Postgres error 23505).
    UniqueViolation,
    Unavailable,
}

/// One method is one SQL statement, one round trip to the database.
///
/// The methods are declared as `fn ... -> impl Future<Output = ...> + Send`
/// rather than `async fn`, so every implementation's future is `Send` and a
/// caller can `tokio::spawn` it. Implementations may still be `async fn`.
pub trait Store {
    /// `SELECT ... FROM orders WHERE customer = $1 ORDER BY id`
    fn orders_for(&self, customer: u64)
    -> impl Future<Output = Result<Vec<Order>, DbError>> + Send;
    /// `SELECT ... FROM order_lines WHERE order_id = $1 ORDER BY id`
    fn lines_for(&self, order_id: u64) -> impl Future<Output = Result<Vec<Line>, DbError>> + Send;
    /// `SELECT ... FROM order_lines WHERE order_id = ANY($1) ORDER BY order_id, id`
    fn lines_for_orders(
        &self,
        order_ids: &[u64],
    ) -> impl Future<Output = Result<Vec<Line>, DbError>> + Send;
    /// `SELECT EXISTS (SELECT 1 FROM enrolments WHERE user_id = $1 AND track = $2)`
    fn is_enrolled(
        &self,
        user: u64,
        track: &str,
    ) -> impl Future<Output = Result<bool, DbError>> + Send;
    /// `INSERT INTO enrolments (user_id, track) VALUES ($1, $2)`: fails with
    /// `UniqueViolation` if the row exists.
    fn insert_enrolment(
        &self,
        user: u64,
        track: &str,
    ) -> impl Future<Output = Result<(), DbError>> + Send;
    /// `INSERT ... ON CONFLICT (user_id, track) DO NOTHING`: returns whether a
    /// row was inserted.
    fn insert_enrolment_if_absent(
        &self,
        user: u64,
        track: &str,
    ) -> impl Future<Output = Result<bool, DbError>> + Send;
}

#[derive(Debug, PartialEq, Eq)]
pub struct OrderWithLines {
    pub order: Order,
    pub lines: Vec<Line>,
}

/// A customer's orders, oldest first, each with its lines in order.
pub async fn order_history<S: Store>(
    store: &S,
    customer: u64,
) -> Result<Vec<OrderWithLines>, DbError> {
    let orders = store.orders_for(customer).await?;
    if orders.is_empty() {
        return Ok(Vec::new());
    }
    // One query for every order's lines, grouped here: 2 round trips, not 1 + N.
    let ids: Vec<u64> = orders.iter().map(|o| o.id).collect();
    let mut by_order: HashMap<u64, Vec<Line>> = HashMap::new();
    for line in store.lines_for_orders(&ids).await? {
        by_order.entry(line.order_id).or_default().push(line);
    }
    Ok(orders
        .into_iter()
        .map(|order| {
            let lines = by_order.remove(&order.id).unwrap_or_default();
            OrderWithLines { order, lines }
        })
        .collect())
}

/// Enrols `user` in `track`. Enrolling twice is not an error.
pub async fn enrol<S: Store>(store: &S, user: u64, track: &str) -> Result<(), DbError> {
    // One statement: the unique constraint decides, so two concurrent
    // requests cannot both see "absent" and then collide.
    store.insert_enrolment_if_absent(user, track).await?;
    Ok(())
}
