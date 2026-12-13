// aux: deserialisation time per event for each enum representation (serde_json)
use std::hint::black_box;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

macro_rules! event {
    ($name:ident $(, $attr:meta)?) => {
        #[derive(Serialize, Deserialize)]
        $(#[$attr])?
        pub enum $name {
            Shipped { order_id: u64, tracking: String, carrier: String },
            Refunded { order_id: u64, amount_cents: u64, reason: String },
            Cancelled { order_id: u64, reason: String },
        }

        impl $name {
            fn sample(i: u64) -> Self {
                match i % 3 {
                    0 => Self::Shipped { order_id: i, tracking: format!("1Z{i:08}"), carrier: "ups".into() },
                    1 => Self::Refunded { order_id: i, amount_cents: i * 7, reason: "damaged".into() },
                    _ => Self::Cancelled { order_id: i, reason: "changed mind".into() },
                }
            }
        }
    };
}

event!(External);
event!(Internal, serde(tag = "type"));
event!(Adjacent, serde(tag = "type", content = "data"));
event!(Untagged, serde(untagged));

const N: u64 = 30_000;

fn bench<T: Serialize + DeserializeOwned>(label: &str, make: fn(u64) -> T) {
    let events: Vec<T> = (0..N).map(make).collect();
    let json = serde_json::to_string(&events).unwrap();
    let mut best = Duration::MAX;
    for _ in 0..9 {
        let started = Instant::now();
        let parsed: Vec<T> = serde_json::from_str(black_box(&json)).unwrap();
        best = best.min(started.elapsed());
        black_box(parsed);
    }
    let per = best / N as u32;
    println!(
        "{label:<10} {:>5} bytes/event  {per:>8.0?}/event",
        json.len() as u64 / N
    );
}

fn main() {
    bench("external", External::sample);
    bench("internal", Internal::sample);
    bench("adjacent", Adjacent::sample);
    bench("untagged", Untagged::sample);
}
