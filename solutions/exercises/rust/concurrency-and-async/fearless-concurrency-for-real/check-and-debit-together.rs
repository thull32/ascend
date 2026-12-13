use std::sync::Mutex;
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum WithdrawError {
    Insufficient { balance: i64, requested: i64 },
    Declined,
}

/// Asks the fraud service about a withdrawal. Takes 50 ms; approves
/// anything up to 10,000.
pub async fn fraud_check(amount: i64) -> bool {
    tokio::time::sleep(Duration::from_millis(50)).await;
    amount <= 10_000
}

pub struct Account {
    balance: Mutex<i64>,
}

impl Account {
    pub fn new(balance: i64) -> Self {
        Account {
            balance: Mutex::new(balance),
        }
    }

    pub fn balance(&self) -> i64 {
        *self.balance.lock().unwrap()
    }

    /// Takes `amount` out of the account and returns the new balance.
    /// The balance must never go below zero.
    pub async fn withdraw(&self, amount: i64) -> Result<i64, WithdrawError> {
        // The slow call happens first, with no lock held.
        if !fraud_check(amount).await {
            return Err(WithdrawError::Declined);
        }
        // The check and the debit are one critical section: nothing can run
        // between them, so the balance the check saw is the one we debit.
        let mut balance = self.balance.lock().unwrap();
        if *balance < amount {
            return Err(WithdrawError::Insufficient {
                balance: *balance,
                requested: amount,
            });
        }
        *balance -= amount;
        Ok(*balance)
    }
}
