//! Moving credit between two accounts in one transaction, written against a
//! small `Bank` trait shaped like sqlx's `Pool::begin` and `Transaction`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BankError {
    UnknownAccount(String),
    InsufficientFunds { account: String, balance: u64 },
    Unavailable,
}

/// The methods are declared as `fn ... -> impl Future<Output = ...> + Send`
/// rather than `async fn`, so every implementation's future is `Send` and a
/// caller can `tokio::spawn` it. Implementations may still be `async fn`.
pub trait Bank {
    type Tx: Transaction;

    /// `BEGIN` on a pooled connection.
    fn begin(&self) -> impl Future<Output = Result<Self::Tx, BankError>> + Send;
}

/// Like `sqlx::Transaction`: dropping one that was neither committed nor
/// rolled back rolls it back.
pub trait Transaction {
    /// `UPDATE accounts SET balance = balance - $2 WHERE id = $1 AND balance >= $2`
    fn debit(
        &mut self,
        account: &str,
        cents: u64,
    ) -> impl Future<Output = Result<(), BankError>> + Send;
    /// `UPDATE accounts SET balance = balance + $2 WHERE id = $1`
    fn credit(
        &mut self,
        account: &str,
        cents: u64,
    ) -> impl Future<Output = Result<(), BankError>> + Send;
    /// `INSERT INTO transfers (...) VALUES (...) RETURNING id`
    fn record(
        &mut self,
        from: &str,
        to: &str,
        cents: u64,
    ) -> impl Future<Output = Result<u64, BankError>> + Send;
    fn commit(self) -> impl Future<Output = Result<(), BankError>> + Send;
    fn rollback(self) -> impl Future<Output = Result<(), BankError>> + Send;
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
