use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinSet;

/// A stand-in for the HTTP server: whether it accepts new connections, and
/// how many are open. Leave it as it is.
#[derive(Clone)]
pub struct Server {
    state: watch::Sender<(bool, usize)>,
}

/// An open connection. Dropping it closes it.
pub struct Connection {
    server: Server,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.server.state.send_modify(|(_, open)| *open -= 1);
    }
}

impl Default for Server {
    fn default() -> Server {
        Server::new()
    }
}

impl Server {
    pub fn new() -> Server {
        Server {
            state: watch::Sender::new((true, 0)),
        }
    }

    /// A new connection, or `None` once the server has stopped accepting.
    pub fn connect(&self) -> Option<Connection> {
        let mut accepted = false;
        self.state.send_modify(|(accepting, open)| {
            if *accepting {
                *open += 1;
                accepted = true;
            }
        });
        accepted.then(|| Connection {
            server: self.clone(),
        })
    }

    /// Closes the listener. Open connections are not touched.
    pub fn stop_accepting(&self) {
        self.state.send_modify(|(accepting, _)| *accepting = false);
    }

    pub fn open_connections(&self) -> usize {
        self.state.borrow().1
    }

    /// Resolves once no connection is open.
    pub async fn all_closed(&self) {
        let mut rx = self.state.subscribe();
        let _ = rx.wait_for(|(_, open)| *open == 0).await;
    }
}

/// How long each stage of shutdown may take.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub drain: Duration,
    pub tasks: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Everything finished on its own.
    Clean,
    /// The deadline passed first; what was left was abandoned.
    TimedOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub drain: Outcome,
    pub tasks: Outcome,
}

/// Called when SIGTERM arrives. Stops accepting at once, lets open
/// connections finish for at most `limits.drain`, then lets background
/// tasks finish for at most `limits.tasks`, and cancels any still running
/// before it returns.
pub async fn shutdown(server: &Server, tasks: &mut JoinSet<()>, limits: Limits) -> Report {
    server.stop_accepting();
    let drain = match tokio::time::timeout(limits.drain, server.all_closed()).await {
        Ok(()) => Outcome::Clean,
        Err(_) => Outcome::TimedOut,
    };
    let finished = tokio::time::timeout(limits.tasks, async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    let tasks_outcome = match finished {
        Ok(()) => Outcome::Clean,
        Err(_) => {
            tasks.shutdown().await;
            Outcome::TimedOut
        }
    };
    Report {
        drain,
        tasks: tasks_outcome,
    }
}
