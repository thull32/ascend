use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::routing::post;

#[derive(Clone)]
pub struct Db;

impl Db {
    pub async fn save_hits(&self, _token: &str, _hits: u64) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub struct Sessions {
    hits: Mutex<HashMap<String, u64>>,
    db: Db,
}

async fn touch(State(sessions): State<Arc<Sessions>>, Path(token): Path<String>) -> String {
    let mut hits = sessions.hits.lock().unwrap();
    let n = hits.entry(token.clone()).or_insert(0);
    *n += 1;
    sessions.db.save_hits(&token, *n).await;
    n.to_string()
}

fn main() {
    let sessions = Arc::new(Sessions {
        hits: Mutex::default(),
        db: Db,
    });
    let _app: Router = Router::new()
        .route("/sessions/{token}/touch", post(touch))
        .with_state(sessions);
}
