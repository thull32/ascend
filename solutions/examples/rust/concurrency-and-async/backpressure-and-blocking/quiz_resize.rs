use std::sync::Arc;

use tokio::sync::Semaphore;
use tokio::task::JoinSet;

pub struct Image(Vec<u8>);
pub struct Thumbnail(usize);

fn make_thumbnail(image: &Image) -> Thumbnail {
    Thumbnail(image.0.len() / 16)
}

async fn resize_all(images: Vec<Image>) -> Vec<Thumbnail> {
    let permits = Arc::new(Semaphore::new(8));
    let mut tasks = JoinSet::new();
    for image in images {
        let permits = Arc::clone(&permits);
        tasks.spawn(async move {
            let _permit = permits.acquire_owned().await.unwrap();
            make_thumbnail(&image) // ~40 ms of CPU, no await
        });
    }
    tasks.join_all().await
}

#[tokio::main]
async fn main() {
    let thumbs = resize_all(vec![Image(vec![0; 64]), Image(vec![0; 32])]).await;
    let sizes: Vec<usize> = thumbs.iter().map(|t| t.0).collect();
    println!("{sizes:?}");
}
