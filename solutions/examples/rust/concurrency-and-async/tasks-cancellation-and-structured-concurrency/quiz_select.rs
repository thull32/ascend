use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;
use tokio::time::Interval;

fn handle(_msg: Option<String>) {}
fn parse(_n: std::io::Result<usize>, _header: &[u8; 4]) {}
fn send_ping() {}

pub async fn serve(
    mut rx: mpsc::Receiver<String>,
    mut socket: impl AsyncRead + Unpin,
    mut tick: Interval,
) {
    let mut header = [0u8; 4];
    loop {
        tokio::select! {
            msg = rx.recv() => handle(msg),
            n = socket.read_exact(&mut header) => parse(n, &header),
            _ = tick.tick() => send_ping(),
        }
    }
}

fn main() {}
