use bytes::{Buf, BytesMut};
use std::io;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::{Instant, interval_at};

/// Reads 8-byte big-endian frames from `conn` until the peer closes it, and
/// calls `heartbeat` every `every` while it waits (the protocol needs a
/// keep-alive). A connection that closes part-way through a frame is an
/// `UnexpectedEof` error.
pub async fn read_frames<R, F>(
    mut conn: R,
    every: Duration,
    mut heartbeat: F,
) -> io::Result<Vec<u64>>
where
    R: AsyncRead + Unpin,
    F: FnMut(),
{
    let mut frames = Vec::new();
    // Bytes received but not yet framed live here, outside the select!, so a
    // heartbeat that wins the race cannot take them with it.
    let mut buf = BytesMut::with_capacity(64);
    let mut ticks = interval_at(Instant::now() + every, every);
    loop {
        while buf.len() >= 8 {
            frames.push(buf.get_u64());
        }
        tokio::select! {
            // `read_buf` is cancel safe: if the tick wins, no bytes were read.
            res = conn.read_buf(&mut buf) => match res? {
                0 if buf.is_empty() => return Ok(frames),
                0 => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "connection closed in the middle of a frame",
                    ));
                }
                _ => {}
            },
            _ = ticks.tick() => heartbeat(),
        }
    }
}
