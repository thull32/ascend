use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub id: u64,
    pub customer: String,
    pub cents: u64,
    pub refunded: bool,
}

impl Order {
    pub fn is_refunded(&self) -> bool {
        self.refunded
    }

    pub fn customer_key(&self) -> String {
        self.customer.to_lowercase()
    }
}

// Each callback is called here, repeatedly, and dropped: a generic `FnMut`
// accepts closures, functions, methods, `&closure` and `Box<dyn Fn>` alike,
// and lets the call inline.

/// How many orders match `keep`.
pub fn count_where(orders: &[Order], mut keep: impl FnMut(&Order) -> bool) -> usize {
    orders.iter().filter(|&o| keep(o)).count()
}

/// The sum of `amount` over every order.
pub fn total_by(orders: &[Order], amount: impl FnMut(&Order) -> u64) -> u64 {
    orders.iter().map(amount).sum()
}

/// Order totals grouped by `key`, in key order.
pub fn group_totals(
    orders: &[Order],
    mut key: impl FnMut(&Order) -> String,
) -> BTreeMap<String, u64> {
    let mut groups = BTreeMap::new();
    for order in orders {
        *groups.entry(key(order)).or_insert(0) += order.cents;
    }
    groups
}

/// The customers who have a refunded order, trimmed, without duplicates.
pub fn refunded_customers(orders: &[Order]) -> Vec<String> {
    let mut names: Vec<String> = orders
        .iter()
        .filter(|o| o.is_refunded())
        .map(|o| o.customer.trim())
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
}
