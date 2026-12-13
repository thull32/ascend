use futures::future::BoxFuture;

/// Dyn-compatible: the method returns a boxed future instead of an anonymous one.
pub trait Notifier: Send + Sync {
    fn notify<'a>(&'a self, user_id: u64, message: &'a str) -> BoxFuture<'a, Result<(), String>>;
}

pub struct Email;

impl Notifier for Email {
    fn notify<'a>(&'a self, user_id: u64, message: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            tokio::task::yield_now().await;
            println!("email to {user_id}: {message}");
            Ok(())
        })
    }
}

/// The same trait with `#[async_trait]`: the macro writes the boxing for you.
#[async_trait::async_trait]
pub trait Channel: Send + Sync {
    async fn deliver(&self, user_id: u64, message: &str) -> Result<(), String>;
}

pub struct Push;

#[async_trait::async_trait]
impl Channel for Push {
    async fn deliver(&self, user_id: u64, message: &str) -> Result<(), String> {
        tokio::task::yield_now().await;
        println!("push to {user_id}: {message}");
        Ok(())
    }
}

#[tokio::main]
async fn main() {
    // Chosen at run time from configuration: a heterogeneous list needs `dyn`.
    let notifiers: Vec<Box<dyn Notifier>> = vec![Box::new(Email)];
    let channels: Vec<Box<dyn Channel>> = vec![Box::new(Push)];
    for n in &notifiers {
        n.notify(7, "build finished").await.expect("sent");
    }
    for c in &channels {
        c.deliver(7, "build finished").await.expect("sent");
    }
}
