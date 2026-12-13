use std::sync::Arc;

/// Generates `Notifier`, the same trait with `+ Send` on every returned future.
#[trait_variant::make(Notifier: Send)]
pub trait LocalNotifier {
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String>;
}

pub struct Email;

impl Notifier for Email {
    async fn notify(&self, user_id: u64, message: &str) -> Result<(), String> {
        tokio::task::yield_now().await;
        println!("email to {user_id}: {message}");
        Ok(())
    }
}

/// Generic over any `Send` implementation, and spawnable.
pub async fn notify_later<N: Notifier + Send + Sync + 'static>(notifier: Arc<N>, user_id: u64, message: String) {
    let task = tokio::spawn(async move { notifier.notify(user_id, &message).await });
    task.await.expect("notify task").expect("notify succeeded");
}

#[tokio::main]
async fn main() {
    notify_later(Arc::new(Email), 7, "your export is ready".to_string()).await;
}
