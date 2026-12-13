use std::cell::RefCell;
use std::collections::HashMap;

/// Alerts run when a sale leaves this many units or fewer.
pub const LOW_STOCK: u32 = 2;

type Alert = Box<dyn Fn(&Store, &str)>;

/// A single-threaded store. Alerts receive the store itself, so they can
/// read it or restock it.
#[derive(Default)]
pub struct Store {
    stock: RefCell<HashMap<String, u32>>,
    alerts: RefCell<Vec<Alert>>,
}

impl Store {
    pub fn restock(&self, sku: &str, units: u32) {
        *self.stock.borrow_mut().entry(sku.to_string()).or_insert(0) += units;
    }

    pub fn available(&self, sku: &str) -> u32 {
        self.stock.borrow().get(sku).copied().unwrap_or(0)
    }

    pub fn on_low_stock(&self, alert: impl Fn(&Store, &str) + 'static) {
        self.alerts.borrow_mut().push(Box::new(alert));
    }

    /// Sells `units` of `sku`. Returns `false`, and changes nothing, if the
    /// store does not have that many. Runs every alert when the sale leaves
    /// `LOW_STOCK` units or fewer.
    pub fn sell(&self, sku: &str, units: u32) -> bool {
        // The mutable borrow of `stock` lives only inside this block, so it
        // has ended before any alert can call back into the store.
        let left = {
            let mut stock = self.stock.borrow_mut();
            let Some(on_hand) = stock.get_mut(sku) else {
                return false;
            };
            if *on_hand < units {
                return false;
            }
            *on_hand -= units;
            *on_hand
        };
        if left <= LOW_STOCK {
            for alert in self.alerts.borrow().iter() {
                alert(self, sku);
            }
        }
        true
    }
}
