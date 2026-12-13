//! Moving credit between two accounts in one transaction, written against a
//! small `Bank` trait shaped like sqlx's `Pool::begin` and `Transaction`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BankError {
    UnknownAccount(String),
    InsufficientFunds { account: String, balance: u64 },
    Unavailable,
}

#[allow(
    async_fn_in_trait,
    reason = "the tests run on one thread; no Send bound is needed"
)]
pub trait Bank {
    type Tx: Transaction;

    /// `BEGIN` on a pooled connection.
    async fn begin(&self) -> Result<Self::Tx, BankError>;
}

/// Like `sqlx::Transaction`: dropping one that was neither committed nor
/// rolled back rolls it back.
#[allow(
    async_fn_in_trait,
    reason = "the tests run on one thread; no Send bound is needed"
)]
pub trait Transaction {
    /// `UPDATE accounts SET balance = balance - $2 WHERE id = $1 AND balance >= $2`
    async fn debit(&mut self, account: &str, cents: u64) -> Result<(), BankError>;
    /// `UPDATE accounts SET balance = balance + $2 WHERE id = $1`
    async fn credit(&mut self, account: &str, cents: u64) -> Result<(), BankError>;
    /// `INSERT INTO transfers (...) VALUES (...) RETURNING id`
    async fn record(&mut self, from: &str, to: &str, cents: u64) -> Result<u64, BankError>;
    async fn commit(self) -> Result<(), BankError>;
    async fn rollback(self) -> Result<(), BankError>;
}

/// Moves `cents` from one account to another and returns the transfer's id.
/// Either all three statements take effect or none does.
pub async fn transfer<B: Bank>(
    bank: &B,
    from: &str,
    to: &str,
    cents: u64,
) -> Result<u64, BankError> {
    let mut tx = bank.begin().await?;
    // Any `?` below drops `tx` uncommitted, which rolls it back.
    tx.debit(from, cents).await?;
    tx.credit(to, cents).await?;
    let id = tx.record(from, to, cents).await?;
    tx.commit().await?;
    Ok(id)
}
