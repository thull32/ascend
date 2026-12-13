//! The same variant, met by a wildcard arm written before it existed.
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

fn counts_as_revenue(state: &OrderState) -> bool {
    match state {
        OrderState::Pending | OrderState::Cancelled { .. } => false,
        _ => true,
    }
}

fn main() {
    let returned = OrderState::Returned {
        paid_at: 1_765_000_000,
        returned_at: 1_765_600_000,
    };
    println!(
        "returned order counts as revenue: {}",
        counts_as_revenue(&returned)
    );
}
