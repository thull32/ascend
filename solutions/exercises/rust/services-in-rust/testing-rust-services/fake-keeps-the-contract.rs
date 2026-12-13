use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: u64,
    pub email: String,
    pub balance_cents: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("account {0} not found")]
    NotFound(u64),
    #[error("{0} is already registered")]
    EmailTaken(String),
    #[error("insufficient funds: {available} available, {requested} requested")]
    InsufficientFunds { available: u64, requested: u64 },
}

/// The accounts table. In production this is Postgres: ids come from a
/// sequence, a unique index on `lower(email)` refuses duplicates, and
/// `transfer` runs in one transaction. Leave the trait as it is.
pub trait AccountStore {
    /// A new account with a zero balance. Ids start at 1 and increase by 1.
    /// An email can be registered once, whatever its case.
    fn create(&mut self, email: &str) -> Result<Account, StoreError>;
    fn get(&self, id: u64) -> Result<Account, StoreError>;
    fn deposit(&mut self, id: u64, cents: u64) -> Result<Account, StoreError>;
    /// Fails with `InsufficientFunds`, changing nothing, if the balance is
    /// lower than `cents`.
    fn withdraw(&mut self, id: u64, cents: u64) -> Result<Account, StoreError>;
    /// Moves `cents` from one account to another: all of it, or nothing.
    fn transfer(&mut self, from: u64, to: u64, cents: u64) -> Result<(), StoreError>;
}

/// The fake the service's unit tests use instead of Postgres.
#[derive(Default)]
pub struct InMemoryAccounts {
    accounts: HashMap<u64, Account>,
    last_id: u64,
}

impl AccountStore for InMemoryAccounts {
    fn create(&mut self, email: &str) -> Result<Account, StoreError> {
        let taken = self
            .accounts
            .values()
            .any(|a| a.email.eq_ignore_ascii_case(email));
        if taken {
            return Err(StoreError::EmailTaken(email.to_string()));
        }
        self.last_id += 1;
        let account = Account {
            id: self.last_id,
            email: email.to_string(),
            balance_cents: 0,
        };
        self.accounts.insert(account.id, account.clone());
        Ok(account)
    }

    fn get(&self, id: u64) -> Result<Account, StoreError> {
        self.accounts
            .get(&id)
            .cloned()
            .ok_or(StoreError::NotFound(id))
    }

    fn deposit(&mut self, id: u64, cents: u64) -> Result<Account, StoreError> {
        let account = self.accounts.get_mut(&id).ok_or(StoreError::NotFound(id))?;
        account.balance_cents += cents;
        Ok(account.clone())
    }

    fn withdraw(&mut self, id: u64, cents: u64) -> Result<Account, StoreError> {
        let account = self.accounts.get_mut(&id).ok_or(StoreError::NotFound(id))?;
        let Some(left) = account.balance_cents.checked_sub(cents) else {
            return Err(StoreError::InsufficientFunds {
                available: account.balance_cents,
                requested: cents,
            });
        };
        account.balance_cents = left;
        Ok(account.clone())
    }

    fn transfer(&mut self, from: u64, to: u64, cents: u64) -> Result<(), StoreError> {
        // Check everything that can fail before changing anything, as the
        // transaction would roll back.
        self.get(to)?;
        self.withdraw(from, cents)?;
        self.deposit(to, cents)?;
        Ok(())
    }
}
