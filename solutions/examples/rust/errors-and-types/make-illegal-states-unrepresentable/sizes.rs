// aux: the sizes quoted for the flags struct, the enum, a newtype and NonZero
#![allow(dead_code)]
use std::mem::size_of;
use std::num::NonZero;

struct FlagsOrder {
    id: u64,
    status: String,
    is_paid: bool,
    paid_at: Option<u64>,
    tracking: Option<String>,
    cancel_reason: Option<String>,
}

enum OrderState {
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

struct EnumOrder {
    id: u64,
    state: OrderState,
}

#[derive(Clone, Copy)]
struct UserId(u64);

fn main() {
    println!("flags struct {}", size_of::<FlagsOrder>());
    println!("enum struct {}", size_of::<EnumOrder>());
    println!("u64 {} UserId {}", size_of::<u64>(), size_of::<UserId>());
    println!(
        "Option<u32> {} Option<NonZero<u32>> {}",
        size_of::<Option<u32>>(),
        size_of::<Option<NonZero<u32>>>()
    );
}
