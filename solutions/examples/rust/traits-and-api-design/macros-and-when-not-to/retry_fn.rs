use std::fmt::Display;

/// Calls `op` up to `attempts` times, logging failures.
pub fn retry<T, E: Display>(attempts: u32, mut op: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        match op() {
            Ok(value) => return Ok(value),
            Err(e) if attempt < attempts => eprintln!("attempt {attempt} failed: {e}"),
            Err(e) => return Err(e),
        }
    }
}

/// Fails twice with a timeout, then returns "42".
fn flaky_read(calls: &mut u32) -> Result<String, String> {
    *calls += 1;
    if *calls < 3 {
        Err(format!("timeout #{calls}"))
    } else {
        Ok("42".to_string())
    }
}

fn load(calls: &mut u32) -> Result<u32, String> {
    retry(3, || {
        let raw = flaky_read(calls)?; // returns from the closure: retried
        raw.parse::<u32>().map_err(|e| e.to_string())
    })
}

fn main() {
    let mut calls = 0;
    let loaded = load(&mut calls);
    println!("{loaded:?} after {calls} call(s)");
}
