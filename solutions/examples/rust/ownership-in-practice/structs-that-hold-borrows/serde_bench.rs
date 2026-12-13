// aux: measures serde_json deserialisation into owned String fields against borrowed &str fields
use serde::Deserialize;
use std::hint::black_box;
use std::time::Instant;

#[derive(Deserialize)]
#[allow(dead_code)]
struct Owned {
    kind: String,
    user: String,
    path: String,
    message: String,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct Borrowed<'a> {
    kind: &'a str,
    user: &'a str,
    path: &'a str,
    message: &'a str,
}

fn main() {
    let lines: Vec<String> = (0..100_000)
        .map(|i| {
            format!(
                r#"{{"kind":"request","user":"user-{i:06}","path":"/api/orders/{i}","message":"served in {} ms from replica eu-west-1b"}}"#,
                i % 97
            )
        })
        .collect();
    for round in 0..5 {
        let t = Instant::now();
        for l in &lines {
            black_box(serde_json::from_str::<Owned>(l).unwrap());
        }
        let owned = t.elapsed().as_secs_f64() / lines.len() as f64 * 1e9;
        let t = Instant::now();
        for l in &lines {
            black_box(serde_json::from_str::<Borrowed>(l).unwrap());
        }
        let borrowed = t.elapsed().as_secs_f64() / lines.len() as f64 * 1e9;
        println!("round {round}: owned {owned:.0} ns/record, borrowed {borrowed:.0} ns/record");
    }
}
