use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub sku: String,
    pub cents: u64,
    pub qty: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub id: u64,
    pub customer: String,
    pub items: Vec<Item>,
}

/// The order's total in cents. It only reads the order, so it borrows it.
fn order_total(order: &Order) -> u64 {
    order.items.iter().map(|i| i.cents * u64::from(i.qty)).sum()
}

/// The ids of every order, in order.
pub fn order_ids(orders: &[Order]) -> Vec<u64> {
    orders.iter().map(|o| o.id).collect()
}

/// Each customer's total spend, highest first (ties by name), at most `n` rows.
pub fn top_customers(orders: &[Order], n: usize) -> Vec<(String, u64)> {
    // Keyed by names borrowed from `orders`: nothing is copied while counting.
    let mut spend: HashMap<&str, u64> = HashMap::new();
    for order in orders {
        *spend.entry(&order.customer).or_insert(0) += order_total(order);
    }
    let mut ranked: Vec<(&str, u64)> = spend.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    // The report outlives this call, so its `n` names are the only copies.
    ranked
        .into_iter()
        .take(n)
        .map(|(customer, total)| (customer.to_string(), total))
        .collect()
}

/// SKUs sold anywhere at a unit price above `cents`, sorted, without repeats.
pub fn premium_skus(orders: &[Order], cents: u64) -> Vec<String> {
    let mut skus: Vec<&str> = orders
        .iter()
        .flat_map(|o| &o.items)
        .filter(|i| i.cents > cents)
        .map(|i| i.sku.as_str())
        .collect();
    skus.sort_unstable();
    skus.dedup();
    skus.into_iter().map(String::from).collect()
}

/// Removes every order of `customer` from `orders` and returns them, oldest
/// first. The other orders stay, in their original order.
pub fn archive(orders: &mut Vec<Order>, customer: &str) -> Vec<Order> {
    // Take the whole Vec out of `&mut`, leaving an empty one, then split it
    // by value: every order moves exactly once and none is copied.
    let (archived, kept) = std::mem::take(orders)
        .into_iter()
        .partition(|o| o.customer == customer);
    *orders = kept;
    archived
}
