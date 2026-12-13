// aux: what opt-level costs in throughput: JSON round trips of a small request body
use std::hint::black_box;
use std::time::Instant;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Job {
    id: u64,
    queue: String,
    attempts: u32,
    payload: Vec<u32>,
    tags: Vec<String>,
}

fn main() {
    let job = Job {
        id: 42,
        queue: "emails".to_string(),
        attempts: 3,
        payload: (0..32).collect(),
        tags: vec!["urgent".to_string(), "eu-west".to_string()],
    };
    const N: u32 = 1_000_000;
    let start = Instant::now();
    for _ in 0..N {
        let text = serde_json::to_string(black_box(&job)).expect("a Job serialises");
        let back: Job = serde_json::from_str(black_box(&text)).expect("and parses back");
        black_box(back);
    }
    let ns = start.elapsed().as_nanos() as f64 / f64::from(N);
    println!("{ns:.0} ns per round trip");
}
