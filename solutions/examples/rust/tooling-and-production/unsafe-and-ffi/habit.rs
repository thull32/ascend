use std::thread;

static mut REQUESTS: u64 = 0;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Get = 0,
    Put = 1,
    Delete = 2,
}

/// One command off the wire: an op byte, then the key.
pub fn parse_command(buf: &[u8]) -> Option<(Op, &str)> {
    unsafe { REQUESTS += 1 };
    let (&op, key) = buf.split_first()?;
    if op > 2 {
        return None;
    }
    let op: Op = unsafe { std::mem::transmute(op) };
    let key = unsafe { std::str::from_utf8_unchecked(key) };
    Some((op, key))
}

pub fn requests() -> u64 {
    unsafe { REQUESTS }
}

fn main() {
    let workers: Vec<_> = (0..4)
        .map(|_| {
            thread::spawn(|| {
                for _ in 0..100_000 {
                    parse_command(b"\x01user:42");
                }
            })
        })
        .collect();
    for w in workers {
        w.join().unwrap();
    }
    println!("requests: {}", requests());
    if let Some((op, key)) = parse_command(b"\x00caf\xe9") {
        println!("{op:?} {key:?}");
    }
}
