use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use futures::future::join_all;
use serde::Deserialize;
use tokio::sync::mpsc;

#[derive(Debug, Deserialize)]
pub struct Event {
    pub user_id: u64,
    pub kind: String,
}

/// `POST /events`: accept now, process later.
async fn ingest(
    State(queue): State<mpsc::UnboundedSender<Event>>,
    Json(event): Json<Event>,
) -> StatusCode {
    let _ = queue.send(event);
    StatusCode::ACCEPTED
}

/// The worker: one event at a time, each a few database writes.
async fn process_events(mut queue: mpsc::UnboundedReceiver<Event>) {
    while let Some(event) = queue.recv().await {
        let followers = load_followers(event.user_id).await;
        notify_all(&followers, &event).await;
    }
}

/// Tell every follower, all at once.
async fn notify_all(followers: &[u64], event: &Event) {
    join_all(followers.iter().map(|&f| push_notification(f, &event.kind))).await;
}

async fn load_followers(user_id: u64) -> Vec<u64> {
    (0..user_id % 1000).collect()
}

async fn push_notification(_follower: u64, _kind: &str) {
    tokio::time::sleep(Duration::from_millis(20)).await;
}

#[tokio::main]
async fn main() {
    let (tx, rx) = mpsc::unbounded_channel();
    let worker = tokio::spawn(process_events(rx));
    let event = Event { user_id: 42, kind: "signup".into() };
    println!("{}", ingest(State(tx), Json(event)).await);
    worker.await.unwrap();
}
