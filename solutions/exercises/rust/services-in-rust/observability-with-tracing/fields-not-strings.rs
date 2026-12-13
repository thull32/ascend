#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    U64(u64),
    Str(String),
}

/// Where events go: `tracing` in production, a recording fake in the tests.
/// Leave it as it is.
pub trait Recorder {
    fn event(&self, level: Level, message: &str, fields: &[(&'static str, Value)]);
}

pub struct Order<'a> {
    pub order_id: u64,
    pub user_id: u64,
    pub total_cents: u64,
    pub coupon: Option<&'a str>,
    pub card_number: &'a str,
}

/// Orders above this total are flagged for review.
pub const REVIEW_ABOVE_CENTS: u64 = 100_000;

/// Records what happened to an order. (Charging the card is elsewhere.)
pub fn record_order(rec: &dyn Recorder, order: &Order) {
    let order_id = ("order_id", Value::U64(order.order_id));
    rec.event(
        Level::Info,
        "order placed",
        &[
            order_id.clone(),
            ("user_id", Value::U64(order.user_id)),
            ("total_cents", Value::U64(order.total_cents)),
        ],
    );
    if let Some(code) = order.coupon {
        rec.event(
            Level::Info,
            "coupon applied",
            &[order_id.clone(), ("coupon", Value::Str(code.to_string()))],
        );
    }
    if order.total_cents > REVIEW_ABOVE_CENTS {
        rec.event(
            Level::Warn,
            "order needs review",
            &[order_id, ("total_cents", Value::U64(order.total_cents))],
        );
    }
}
