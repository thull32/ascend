use std::future::Future;
use std::sync::Arc;

pub trait Notifier: Send + Sync {
    fn notify(&self, user_id: u64, message: &str) -> impl Future<Output = Result<(), String>> + Send;
}

pub struct Email;

impl Notifier for Email {
    // An implementation may still be written as `async fn`.
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String> {
        tokio::task::yield_now().await;
        println!("email to {user_id}: {message}");
        Ok(())
    }
}

pub fn notify_later<N: Notifier + 'static>(notifier: Arc<N>, user_id: u64, message: String) {
    tokio::spawn(async move {
        let _ = notifier.notify(user_id, &message).await;
    });
}

#[tokio::main]
async fn main() {
    notify_later(Arc::new(Email), 7, "your export is ready".to_string());
    tokio::task::yield_now().await;
}
