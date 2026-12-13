//! A variant added later: every exhaustive match must decide what it means.
#[derive(Debug, Clone, PartialEq)]
pub enum OrderState {
    Pending,
    Paid {
        paid_at: u64,
    },
    Shipped {
        paid_at: u64,
        tracking: String,
    },
    Cancelled {
        reason: String,
        refund_of: Option<u64>,
    },
    Returned {
        paid_at: u64,
        returned_at: u64,
    },
}

impl OrderState {
    fn name(&self) -> &'static str {
        match self {
            OrderState::Pending => "pending",
            OrderState::Paid { .. } => "paid",
            OrderState::Shipped { .. } => "shipped",
            OrderState::Cancelled { .. } => "cancelled",
        }
    }
}

fn main() {
    println!("{}", OrderState::Pending.name());
}
