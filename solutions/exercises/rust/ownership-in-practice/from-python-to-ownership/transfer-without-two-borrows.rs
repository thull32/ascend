use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq)]
pub enum TransferError {
    UnknownAccount(String),
    Insufficient { available: u64, requested: u64 },
    SameAccount,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub counterparty: String,
    pub amount: i64,
}

#[derive(Debug, Default)]
pub struct Account {
    pub balance: u64,
    pub entries: Vec<Entry>,
}

#[derive(Default)]
pub struct Ledger {
    accounts: HashMap<String, Account>,
}

impl Ledger {
    pub fn open(&mut self, name: String, balance: u64) {
        self.accounts.insert(
            name,
            Account {
                balance,
                entries: Vec::new(),
            },
        );
    }

    pub fn account(&self, name: &str) -> Option<&Account> {
        self.accounts.get(name)
    }

    /// Moves `amount` from `from` to `to` and records an entry on both sides.
    /// A transfer that fails changes nothing.
    pub fn transfer(&mut self, from: &str, to: &str, amount: u64) -> Result<(), TransferError> {
        if from == to {
            return Err(TransferError::SameAccount);
        }
        // Two exclusive borrows into one map are fine when the map proves they
        // are disjoint. It panics on equal keys, hence the check above.
        let [source, target] = self.accounts.get_disjoint_mut([from, to]);
        let (Some(source), Some(target)) = (source, target) else {
            let missing = if self.accounts.contains_key(from) {
                to
            } else {
                from
            };
            return Err(TransferError::UnknownAccount(missing.to_string()));
        };
        if source.balance < amount {
            return Err(TransferError::Insufficient {
                available: source.balance,
                requested: amount,
            });
        }
        let signed = i64::try_from(amount).expect("a balance should fit in an i64");
        source.balance -= amount;
        source.entries.push(Entry {
            counterparty: to.to_string(),
            amount: -signed,
        });
        target.balance += amount;
        target.entries.push(Entry {
            counterparty: from.to_string(),
            amount: signed,
        });
        Ok(())
    }
}
