use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq)]
pub enum ReserveError {
    UnknownSku(String),
    Insufficient {
        sku: String,
        available: u32,
        requested: u32,
    },
    UnknownHold(u64),
}

struct Hold {
    id: u64,
    sku: String,
    quantity: u32,
}

pub struct Inventory {
    stock: HashMap<String, u32>,
    holds: Vec<Hold>,
    next_id: u64,
}

impl Inventory {
    pub fn new(stock: &[(&str, u32)]) -> Self {
        Inventory {
            stock: stock
                .iter()
                .map(|&(sku, units)| (sku.to_string(), units))
                .collect(),
            holds: Vec::new(),
            next_id: 1,
        }
    }

    /// Units on hand, or `None` if this inventory has never stocked `sku`.
    pub fn available(&self, sku: &str) -> Option<u32> {
        self.stock.get(sku).copied()
    }

    /// Takes `quantity` units out of stock and returns the hold's id.
    pub fn reserve(&mut self, sku: &str, quantity: u32) -> Result<u64, ReserveError> {
        let on_hand = self
            .stock
            .get_mut(sku)
            .ok_or_else(|| ReserveError::UnknownSku(sku.to_string()))?;
        let Some(left) = on_hand.checked_sub(quantity) else {
            return Err(ReserveError::Insufficient {
                sku: sku.to_string(),
                available: *on_hand,
                requested: quantity,
            });
        };
        *on_hand = left;

        let id = self.next_id;
        self.next_id += 1;
        self.holds.push(Hold {
            id,
            sku: sku.to_string(),
            quantity,
        });
        Ok(id)
    }

    /// Cancels a hold and puts its units back in stock.
    pub fn release(&mut self, hold_id: u64) -> Result<(), ReserveError> {
        let position = self
            .holds
            .iter()
            .position(|h| h.id == hold_id)
            .ok_or(ReserveError::UnknownHold(hold_id))?;
        let hold = self.holds.swap_remove(position);
        let on_hand = self
            .stock
            .get_mut(&hold.sku)
            .expect("a held sku should be stocked: holds are only made for stocked skus");
        *on_hand += hold.quantity;
        Ok(())
    }
}
