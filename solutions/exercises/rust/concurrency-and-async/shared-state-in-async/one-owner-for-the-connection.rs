use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

/// Stands in for one connection to the audit store. Lines must be written one
/// at a time and in order; each write takes 1 ms. Dropping the connection
/// closes it.
pub struct Conn {
    wire: mpsc::UnboundedSender<String>,
}

impl Conn {
    pub fn new(wire: mpsc::UnboundedSender<String>) -> Self {
        Conn { wire }
    }

    pub async fn write_line(&mut self, line: String) {
        tokio::time::sleep(Duration::from_millis(1)).await;
        let _ = self.wire.send(line);
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let _ = self.wire.send("CLOSE".to_string());
    }
}

enum Command {
    Record {
        event: String,
        reply: oneshot::Sender<u64>,
    },
    Written {
        reply: oneshot::Sender<u64>,
    },
}

/// The actor: the only owner of the connection and the sequence number.
struct Writer {
    conn: Conn,
    next_seq: u64,
    inbox: mpsc::Receiver<Command>,
}

impl Writer {
    async fn run(mut self) {
        // Ends when every `AuditLog` has been dropped; `conn` is dropped with `self`.
        while let Some(command) = self.inbox.recv().await {
            match command {
                Command::Record { event, reply } => {
                    let seq = self.next_seq;
                    self.next_seq += 1;
                    self.conn.write_line(format!("{seq} {event}")).await;
                    let _ = reply.send(seq);
                }
                Command::Written { reply } => {
                    let _ = reply.send(self.next_seq - 1);
                }
            }
        }
    }
}

/// Shared by every request handler that needs to record an audit event.
#[derive(Clone)]
pub struct AuditLog {
    tx: mpsc::Sender<Command>,
}

impl AuditLog {
    pub fn new(conn: Conn) -> Self {
        let (tx, inbox) = mpsc::channel(64);
        tokio::spawn(
            Writer {
                conn,
                next_seq: 1,
                inbox,
            }
            .run(),
        );
        AuditLog { tx }
    }

    async fn ask(&self, command: impl FnOnce(oneshot::Sender<u64>) -> Command) -> u64 {
        let (reply, response) = oneshot::channel();
        self.tx
            .send(command(reply))
            .await
            .expect("the writer runs until every handle is dropped");
        response.await.expect("the writer replies to every command")
    }

    /// Writes `event` as `"<seq> <event>"` and returns its sequence number.
    /// Sequence numbers start at 1 and follow the order lines are written in.
    pub async fn record(&self, event: &str) -> u64 {
        let event = event.to_string();
        self.ask(|reply| Command::Record { event, reply }).await
    }

    /// How many events have been written so far.
    pub async fn written(&self) -> u64 {
        self.ask(|reply| Command::Written { reply }).await
    }
}
