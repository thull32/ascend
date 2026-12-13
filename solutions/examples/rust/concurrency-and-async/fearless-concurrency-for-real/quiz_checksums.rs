use std::sync::{Arc, Mutex};
use std::thread;

fn checksum(file: &str) -> u64 {
    file.bytes().map(u64::from).sum()
}

pub fn checksums(files: &[String]) -> Vec<u64> {
    let out = Arc::new(Mutex::new(Vec::new()));
    thread::scope(|s| {
        for f in files {
            let out = Arc::clone(&out);
            s.spawn(move || out.lock().unwrap().push(checksum(f)));
        }
    });
    Arc::try_unwrap(out).unwrap().into_inner().unwrap()
}

/// What the review asks for: each thread returns its result.
pub fn checksums_returned(files: &[String]) -> Vec<u64> {
    thread::scope(|s| {
        let handles: Vec<_> = files.iter().map(|f| s.spawn(move || checksum(f))).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

fn main() {
    let files = vec!["a.csv".to_string(), "b.csv".to_string()];
    println!("{:?} {:?}", checksums(&files), checksums_returned(&files));
}
