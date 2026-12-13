use futures::stream::{self, StreamExt};

async fn lookup(id: &u64) -> u64 {
    *id
}

async fn total(ids: Vec<u64>) -> u64 {
    stream::iter(ids)
        .map(|id| async move { lookup(&id).await })
        .buffer_unordered(4)
        .fold(0, |acc, x| async move { acc + x })
        .await
}

#[tokio::main]
async fn main() {
    println!("{}", tokio::spawn(total(vec![1, 2, 3])).await.unwrap());
}
