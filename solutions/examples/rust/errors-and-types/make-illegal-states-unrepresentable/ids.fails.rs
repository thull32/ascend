//! Two identifiers that are both u64, swapped at a call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UserId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OrderId(pub u64);

pub fn refund(order: OrderId, requested_by: UserId) {
    println!("refunding {order:?} for {requested_by:?}");
}

fn main() {
    let user = UserId(7);
    let order = OrderId(42);
    refund(user, order);
}
