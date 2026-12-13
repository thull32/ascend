// aux: a select! loop that loses bytes with read_exact, and the read_buf version that does not
use bytes::{Buf, BytesMut};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, duplex};
use tokio::time::{interval, sleep};

/// Reads 8-byte frames, sending a heartbeat every 10 ms while it waits. Loses data.
async fn read_frames_lossy(mut conn: impl AsyncRead + Unpin) -> Vec<u64> {
    let mut frames = Vec::new();
    let mut heartbeat = interval(Duration::from_millis(10));
    loop {
        let mut frame = [0u8; 8];
        tokio::select! {
            res = conn.read_exact(&mut frame) => match res {
                Ok(_) => frames.push(u64::from_be_bytes(frame)),
                Err(_) => return frames, // end of stream
            },
            _ = heartbeat.tick() => println!("  heartbeat"),
        }
    }
}

/// The same loop, reading into a buffer the loop owns: `read_buf` is cancel safe.
async fn read_frames(mut conn: impl AsyncRead + Unpin) -> Vec<u64> {
    let mut frames = Vec::new();
    let mut buf = BytesMut::with_capacity(64);
    let mut heartbeat = interval(Duration::from_millis(10));
    loop {
        while buf.len() >= 8 {
            frames.push(buf.get_u64()); // a whole frame is buffered: take it
        }
        tokio::select! {
            res = conn.read_buf(&mut buf) => match res {
                Ok(0) | Err(_) => return frames, // end of stream
                Ok(_) => {}
            },
            _ = heartbeat.tick() => println!("  heartbeat"),
        }
    }
}

/// Sends frames 1, 2 and 3, the second one in two halves 25 ms apart.
async fn send_frames(mut tx: impl tokio::io::AsyncWrite + Unpin) {
    tx.write_all(&1u64.to_be_bytes()).await.unwrap();
    let two = 2u64.to_be_bytes();
    tx.write_all(&two[..4]).await.unwrap();
    sleep(Duration::from_millis(25)).await; // a slow network, mid-frame
    tx.write_all(&two[4..]).await.unwrap();
    tx.write_all(&3u64.to_be_bytes()).await.unwrap();
}

#[tokio::main]
async fn main() {
    let (rx, tx) = duplex(64);
    let writer = tokio::spawn(send_frames(tx));
    println!("read_exact: {:?}", read_frames_lossy(rx).await);
    writer.await.unwrap();

    let (rx, tx) = duplex(64);
    let writer = tokio::spawn(send_frames(tx));
    println!("read_buf:   {:?}", read_frames(rx).await);
    writer.await.unwrap();
}
