//! The same order, with each state carrying exactly the data valid in it.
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

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("cannot {action} an order that is {state}")]
pub struct TransitionError {
    pub action: &'static str,
    pub state: &'static str,
}

#[derive(Debug)]
pub struct Order {
    id: u64,
    state: OrderState,
}

impl Order {
    pub fn new(id: u64) -> Self {
        Order {
            id,
            state: OrderState::Pending,
        }
    }

    pub fn state(&self) -> &OrderState {
        &self.state
    }

    fn refuse(&self, action: &'static str) -> TransitionError {
        TransitionError {
            action,
            state: self.state.name(),
        }
    }

    pub fn pay(&mut self, at: u64) -> Result<(), TransitionError> {
        let OrderState::Pending = self.state else {
            return Err(self.refuse("pay"));
        };
        self.state = OrderState::Paid { paid_at: at };
        Ok(())
    }

    pub fn ship(&mut self, tracking: &str) -> Result<(), TransitionError> {
        let OrderState::Paid { paid_at } = self.state else {
            return Err(self.refuse("ship"));
        };
        self.state = OrderState::Shipped {
            paid_at,
            tracking: tracking.to_string(),
        };
        Ok(())
    }

    pub fn cancel(&mut self, reason: &str) -> Result<(), TransitionError> {
        let refund_of = match self.state {
            OrderState::Pending => None,
            OrderState::Paid { paid_at } => Some(paid_at),
            OrderState::Shipped { .. } | OrderState::Cancelled { .. } => {
                return Err(self.refuse("cancel"));
            }
        };
        self.state = OrderState::Cancelled {
            reason: reason.to_string(),
            refund_of,
        };
        Ok(())
    }
}

fn main() {
    let mut order = Order::new(42);
    order.pay(1_765_000_000).unwrap();
    order.cancel("customer asked").unwrap();
    match order.ship("1Z999") {
        Ok(()) => println!("shipped"),
        Err(e) => println!("refused: {e}"),
    }
    println!("order {}: {:?}", order.id, order.state());
}
