use std::sync::Mutex;
use std::time::Duration;

static CACHE: Mutex<Vec<String>> = Mutex::new(Vec::new());

async fn refresh() {
    let mut cache = CACHE.lock().unwrap();
    println!("refresh: locked, fetching");
    tokio::time::sleep(Duration::from_millis(10)).await; // the fetch, guard still held
    cache.push("fresh".to_string());
    println!("refresh: done");
}

async fn read() {
    println!("read: locking");
    let n = CACHE.lock().unwrap().len();
    println!("read: {n} entries");
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    tokio::join!(refresh(), read());
    println!("both finished");
}
