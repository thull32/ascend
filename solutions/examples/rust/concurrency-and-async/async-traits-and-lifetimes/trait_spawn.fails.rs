use std::sync::Arc;

pub trait Notifier {
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String>;
}

pub struct Email;

impl Notifier for Email {
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String> {
        println!("email to {user_id}: {message}");
        Ok(())
    }
}

/// Sends in the background so the request does not wait.
pub fn notify_later<N: Notifier + Send + Sync + 'static>(notifier: Arc<N>, user_id: u64, message: String) {
    tokio::spawn(async move {
        let _ = notifier.notify(user_id, &message).await;
    });
}

fn main() {}
