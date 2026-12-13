//! The first-month shape: a status string, a flag, and optional fields.
#[derive(Debug)]
pub struct Order {
    pub id: u64,
    pub status: String, // "pending" | "paid" | "shipped" | "cancelled"
    pub is_paid: bool,
    pub paid_at: Option<u64>,
    pub tracking: Option<String>,
    pub cancel_reason: Option<String>,
}

impl Order {
    pub fn new(id: u64) -> Self {
        Order {
            id,
            status: "pending".to_string(),
            is_paid: false,
            paid_at: None,
            tracking: None,
            cancel_reason: None,
        }
    }

    pub fn pay(&mut self, at: u64) {
        self.status = "paid".to_string();
        self.is_paid = true;
        self.paid_at = Some(at);
    }

    pub fn cancel(&mut self, reason: &str) -> Result<(), String> {
        if self.status == "shipped" {
            return Err(format!("order {} has shipped", self.id));
        }
        self.status = "cancelled".to_string();
        self.cancel_reason = Some(reason.to_string());
        Ok(())
    }

    pub fn ship(&mut self, tracking: &str) -> Result<(), String> {
        if !self.is_paid {
            return Err(format!("order {} is not paid", self.id));
        }
        self.status = "shipped".to_string();
        self.tracking = Some(tracking.to_string());
        Ok(())
    }
}

fn main() {
    let mut order = Order::new(42);
    order.pay(1_765_000_000);
    order.cancel("customer asked").unwrap();
    println!("{:?}", order.ship("1Z999"));
    println!("{order:#?}");
}
