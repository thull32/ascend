use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

/// Stands in for one TCP connection to a message broker: frames must be
/// written one at a time, in order, and each write takes a moment.
pub struct Conn {
    written: Vec<String>,
}

impl Conn {
    async fn write_frame(&mut self, frame: String) -> std::io::Result<()> {
        tokio::time::sleep(Duration::from_millis(1)).await;
        self.written.push(frame);
        Ok(())
    }
}

enum Command {
    Publish {
        topic: String,
        payload: String,
        reply: oneshot::Sender<std::io::Result<u64>>,
    },
}

/// The actor: owns the connection and the sequence number. Nothing else can
/// reach either, so neither needs a lock.
struct Publisher {
    conn: Conn,
    next_seq: u64,
    inbox: mpsc::Receiver<Command>,
}

impl Publisher {
    async fn run(mut self) {
        // `recv` returns `None` once every handle has been dropped.
        while let Some(cmd) = self.inbox.recv().await {
            match cmd {
                Command::Publish { topic, payload, reply } => {
                    let seq = self.next_seq;
                    let frame = format!("{seq} {topic} {payload}");
                    let result = self.conn.write_frame(frame).await.map(|()| seq);
                    if result.is_ok() {
                        self.next_seq += 1;
                    }
                    // The caller may have given up (timed out, been cancelled): fine.
                    let _ = reply.send(result);
                }
            }
        }
        println!("publisher: all handles dropped, {} frames written", self.conn.written.len());
    }
}

/// What the rest of the program holds. Cloning it is cloning a channel sender.
#[derive(Clone)]
pub struct PublisherHandle {
    tx: mpsc::Sender<Command>,
}

#[derive(Debug)]
pub enum PublishError {
    Closed,
    Io(std::io::Error),
}

impl PublisherHandle {
    pub fn new(conn: Conn) -> (Self, tokio::task::JoinHandle<()>) {
        // Bounded: when the broker is slow, publishers wait instead of queueing without limit.
        let (tx, inbox) = mpsc::channel(32);
        let actor = Publisher { conn, next_seq: 1, inbox };
        (PublisherHandle { tx }, tokio::spawn(actor.run()))
    }

    pub async fn publish(&self, topic: &str, payload: &str) -> Result<u64, PublishError> {
        let (reply, response) = oneshot::channel();
        let cmd = Command::Publish {
            topic: topic.to_string(),
            payload: payload.to_string(),
            reply,
        };
        self.tx.send(cmd).await.map_err(|_| PublishError::Closed)?;
        response
            .await
            .map_err(|_| PublishError::Closed)?
            .map_err(PublishError::Io)
    }
}

#[tokio::main]
async fn main() {
    let (publisher, actor) = PublisherHandle::new(Conn { written: Vec::new() });
    let mut tasks = tokio::task::JoinSet::new();
    for user in 0..3 {
        let publisher = publisher.clone();
        tasks.spawn(async move { publisher.publish("signups", &format!("user-{user}")).await });
    }
    while let Some(seq) = tasks.join_next().await {
        println!("published as {:?}", seq.expect("task did not panic"));
    }
    drop(publisher); // the last handle: the actor's loop ends
    actor.await.expect("actor did not panic");
}
