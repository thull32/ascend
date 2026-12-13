use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq)]
pub enum InventoryError {
    UnknownSku(String),
    Insufficient { sku: String, available: u32 },
}

#[cfg_attr(test, mockall::automock)]
pub trait Inventory {
    fn available(&self, sku: &str) -> Result<u32, InventoryError>;
    fn reserve(&mut self, sku: &str, quantity: u32) -> Result<(), InventoryError>;
}

/// Reserves every line or reports the first that cannot be reserved.
/// (Version 2: `reserve` already refuses what is not there, so the
/// `available` check before it, a race in production, is gone.)
pub fn place_order(inv: &mut impl Inventory, lines: &[(&str, u32)]) -> Result<(), InventoryError> {
    for (sku, quantity) in lines {
        inv.reserve(sku, *quantity)?;
    }
    Ok(())
}

/// A fake: the real store's behaviour, kept in memory.
#[derive(Default)]
pub struct InMemoryInventory {
    stock: HashMap<String, u32>,
}

impl InMemoryInventory {
    pub fn with(stock: &[(&str, u32)]) -> Self {
        let stock = stock.iter().map(|(s, n)| (s.to_string(), *n)).collect();
        InMemoryInventory { stock }
    }
}

impl Inventory for InMemoryInventory {
    fn available(&self, sku: &str) -> Result<u32, InventoryError> {
        self.stock
            .get(sku)
            .copied()
            .ok_or_else(|| InventoryError::UnknownSku(sku.to_string()))
    }

    fn reserve(&mut self, sku: &str, quantity: u32) -> Result<(), InventoryError> {
        let on_hand = self
            .stock
            .get_mut(sku)
            .ok_or_else(|| InventoryError::UnknownSku(sku.to_string()))?;
        let Some(left) = on_hand.checked_sub(quantity) else {
            return Err(InventoryError::Insufficient {
                sku: sku.to_string(),
                available: *on_hand,
            });
        };
        *on_hand = left;
        Ok(())
    }
}

fn main() {}

#[cfg(test)]
mod tests {
    use super::*;
    use mockall::predicate::eq;

    /// Written against version 1, which asked `available` first.
    #[test]
    fn with_a_mock() {
        let mut inv = MockInventory::new();
        inv.expect_available()
            .with(eq("A-1"))
            .times(1)
            .returning(|_| Ok(5));
        inv.expect_reserve()
            .with(eq("A-1"), eq(2))
            .times(1)
            .returning(|_, _| Ok(()));
        assert_eq!(place_order(&mut inv, &[("A-1", 2)]), Ok(()));
    }

    #[test]
    fn with_a_fake() {
        let mut inv = InMemoryInventory::with(&[("A-1", 5)]);
        assert_eq!(place_order(&mut inv, &[("A-1", 2)]), Ok(()));
        assert_eq!(inv.available("A-1"), Ok(3));
    }
}
