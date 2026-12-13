// aux: the sizes of the internal variant's payloads in the "opaque report" table
use std::mem::size_of;

#[allow(dead_code)]
#[derive(Debug, thiserror::Error)]
enum WithString {
    #[error("not found")]
    NotFound(u64),
    #[error("internal error")]
    Internal(String),
}

#[allow(dead_code)]
#[derive(Debug, thiserror::Error)]
enum WithAnyhow {
    #[error("not found")]
    NotFound(u64),
    #[error("internal error")]
    Internal(#[source] anyhow::Error),
}

fn main() {
    println!("String {}", size_of::<String>());
    println!(
        "Box<dyn Error + Send + Sync> {}",
        size_of::<Box<dyn std::error::Error + Send + Sync>>()
    );
    println!("anyhow::Error {}", size_of::<anyhow::Error>());
    println!("enum with a String payload {}", size_of::<WithString>());
    println!("enum with an anyhow payload {}", size_of::<WithAnyhow>());
}
