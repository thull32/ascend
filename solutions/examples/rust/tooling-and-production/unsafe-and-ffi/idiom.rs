use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

static REQUESTS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Get,
    Put,
    Delete,
}

impl TryFrom<u8> for Op {
    type Error = u8;

    fn try_from(byte: u8) -> Result<Self, u8> {
        match byte {
            0 => Ok(Op::Get),
            1 => Ok(Op::Put),
            2 => Ok(Op::Delete),
            other => Err(other),
        }
    }
}

/// One command off the wire: an op byte, then the key.
pub fn parse_command(buf: &[u8]) -> Option<(Op, &str)> {
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    let (&op, key) = buf.split_first()?;
    let op = Op::try_from(op).ok()?;
    let key = std::str::from_utf8(key).ok()?;
    Some((op, key))
}

pub fn requests() -> u64 {
    REQUESTS.load(Ordering::Relaxed)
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
    println!("{:?}", parse_command(b"\x00caf\xe9"));
}
