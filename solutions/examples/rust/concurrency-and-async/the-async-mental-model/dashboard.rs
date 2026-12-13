// aux: the opening dashboard, sequential then joined, with the time each call starts
use std::time::Duration;
use tokio::time::{Instant, sleep};

#[derive(Debug)]
pub struct Profile {
    pub name: String,
}

async fn fetch_profile(user_id: u64, t0: Instant) -> Profile {
    println!("{:>4} ms  fetch_profile starts", t0.elapsed().as_millis());
    sleep(Duration::from_millis(100)).await; // stands in for a 100 ms service call
    Profile {
        name: format!("user {user_id}"),
    }
}

async fn fetch_orders(_user_id: u64, t0: Instant) -> Vec<u64> {
    println!("{:>4} ms  fetch_orders starts", t0.elapsed().as_millis());
    sleep(Duration::from_millis(50)).await; // stands in for a 50 ms query
    vec![101, 102]
}

async fn dashboard(user_id: u64, t0: Instant) -> (Profile, Vec<u64>) {
    let profile = fetch_profile(user_id, t0); // "start" the profile fetch
    let orders = fetch_orders(user_id, t0).await;
    let profile = profile.await;
    (profile, orders)
}

async fn dashboard_joined(user_id: u64, t0: Instant) -> (Profile, Vec<u64>) {
    tokio::join!(fetch_profile(user_id, t0), fetch_orders(user_id, t0))
}

#[tokio::main]
async fn main() {
    let t0 = Instant::now();
    let (p, o) = dashboard(7, t0).await;
    println!(
        "{:>4} ms  done: {} with {} orders",
        t0.elapsed().as_millis(),
        p.name,
        o.len()
    );

    let t0 = Instant::now();
    let (p, o) = dashboard_joined(7, t0).await;
    println!(
        "{:>4} ms  done: {} with {} orders",
        t0.elapsed().as_millis(),
        p.name,
        o.len()
    );
}
