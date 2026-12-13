//! The same error event, recorded as an error value, under two formatters.
use std::error::Error;
use std::io;

#[derive(Debug, thiserror::Error)]
enum LoadError {
    #[error("loading order {id}")]
    Store {
        id: u64,
        #[source]
        source: io::Error,
    },
}

fn log(e: &LoadError) {
    tracing::error!(error = e as &dyn Error, "request failed");
}

fn main() {
    let e = LoadError::Store {
        id: 1,
        source: io::Error::new(io::ErrorKind::ConnectionRefused, "connection refused"),
    };

    let compact = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_target(false)
        .with_writer(io::stdout)
        .finish();
    tracing::subscriber::with_default(compact, || log(&e));

    let json = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_target(false)
        .with_writer(io::stdout)
        .finish();
    tracing::subscriber::with_default(json, || log(&e));
}
