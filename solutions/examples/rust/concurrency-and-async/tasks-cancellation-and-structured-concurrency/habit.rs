// aux: the opening handler: a client that gives up mid-update, and a receipt task lost at shutdown
use axum::extract::State;
use axum::{Json, Router, routing::post};
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::sleep;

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
    let id = app.db.insert_order(&order.sku).await;
    app.db.reserve_stock(order.quantity).await;
    tokio::spawn(send_receipt(id)); // fire and forget
    Json(id)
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
    println!(
        "at exit: {} orders, {} units reserved",
        app.db.orders.lock().unwrap().len(),
        app.db.reserved.lock().unwrap()
    );
}
