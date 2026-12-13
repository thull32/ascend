// aux: the opening handler fixed: the update runs in a tracked task, and shutdown waits for tracked tasks
use axum::extract::State;
use axum::{Json, Router, routing::post};
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{sleep, timeout};
use tokio_util::task::TaskTracker;

#[derive(Deserialize)]
struct Order {
    sku: String,
    quantity: u32,
}

#[derive(Default)]
struct Db {
    orders: Mutex<Vec<String>>,
    reserved: Mutex<u32>,
}

#[derive(Clone, Default)]
struct App {
    db: Arc<Db>,
    tasks: TaskTracker, // every task the service spawns, so shutdown can wait for them
}

impl Db {
    async fn insert_order(&self, sku: &str) -> u64 {
        sleep(Duration::from_millis(30)).await; // INSERT INTO orders
        let mut orders = self.orders.lock().unwrap();
        orders.push(sku.to_string());
        orders.len() as u64
    }

    async fn reserve_stock(&self, quantity: u32) {
        sleep(Duration::from_millis(200)).await; // UPDATE stock, on a busy table
        *self.reserved.lock().unwrap() += quantity;
    }
}

async fn send_receipt(order_id: u64) {
    sleep(Duration::from_millis(500)).await; // the mail provider
    println!("receipt sent for order {order_id}");
}

async fn place_order(State(app): State<App>, Json(order): Json<Order>) -> Json<u64> {
    // The two writes run in a task the request does not own, so a client that
    // gives up cannot cut the update in half.
    let (db, tasks) = (app.db.clone(), app.tasks.clone());
    let placing = app.tasks.spawn(async move {
        let id = db.insert_order(&order.sku).await;
        db.reserve_stock(order.quantity).await;
        tasks.spawn(send_receipt(id)); // tracked: shutdown waits for it
        id
    });
    Json(placing.await.expect("placing an order should not panic"))
}

#[tokio::main]
async fn main() {
    let app = App::default();
    let router = Router::new()
        .route("/orders", post(place_order))
        .with_state(app.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:47312")
        .await
        .unwrap();
    axum::serve(listener, router)
        .with_graceful_shutdown(sleep(Duration::from_millis(1_000))) // a deploy, a second in
        .await
        .unwrap();
    app.tasks.close();
    let drained = timeout(Duration::from_secs(5), app.tasks.wait())
        .await
        .is_ok();
    println!("tasks drained: {drained}");
    println!(
        "at exit: {} orders, {} units reserved",
        app.db.orders.lock().unwrap().len(),
        app.db.reserved.lock().unwrap()
    );
}
