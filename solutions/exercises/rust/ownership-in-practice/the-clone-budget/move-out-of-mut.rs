use std::mem;

#[derive(Debug, PartialEq, Eq)]
pub enum UploadError {
    NotStarted,
    AlreadyStarted,
    Empty,
}

#[derive(Debug)]
enum State {
    Idle,
    Receiving { name: String, chunks: Vec<Vec<u8>> },
}

/// Receives one file at a time, in chunks.
#[derive(Debug)]
pub struct Uploader {
    state: State,
    completed: Vec<(String, usize)>,
}

impl Default for Uploader {
    fn default() -> Self {
        Uploader {
            state: State::Idle,
            completed: Vec::new(),
        }
    }
}

impl Uploader {
    pub fn start(&mut self, name: &str) -> Result<(), UploadError> {
        if let State::Receiving { .. } = self.state {
            return Err(UploadError::AlreadyStarted);
        }
        self.state = State::Receiving {
            name: name.to_string(),
            chunks: Vec::new(),
        };
        Ok(())
    }

    pub fn push(&mut self, chunk: Vec<u8>) -> Result<(), UploadError> {
        match &mut self.state {
            State::Receiving { chunks, .. } => {
                chunks.push(chunk);
                Ok(())
            }
            State::Idle => Err(UploadError::NotStarted),
        }
    }

    /// Ends the upload and returns the file's bytes, recording its name and
    /// size. An upload with no data yet is refused and stays open.
    pub fn finish(&mut self) -> Result<Vec<u8>, UploadError> {
        // Take the state by value, leaving `Idle` behind; every path below
        // either keeps it that way or puts a state back.
        match mem::replace(&mut self.state, State::Idle) {
            State::Idle => Err(UploadError::NotStarted),
            State::Receiving { name, chunks } if chunks.is_empty() => {
                self.state = State::Receiving { name, chunks };
                Err(UploadError::Empty)
            }
            State::Receiving { name, chunks } => {
                let body = chunks.concat();
                self.completed.push((name, body.len()));
                Ok(body)
            }
        }
    }

    /// Hands over the uploads completed so far and forgets them.
    pub fn take_completed(&mut self) -> Vec<(String, usize)> {
        mem::take(&mut self.completed)
    }
}
