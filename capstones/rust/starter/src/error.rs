//! The one error type of the library.
//!
//! Milestone 1. The variants below are the outcomes SPEC.md's error table
//! names, and the rest of the code matches on them; the messages are yours to
//! improve. Read them as a design to check, not just to fill in: is every
//! variant something a caller can act on?
//!
//! Every fallible operation on jobs returns [`Error`]. Its variants are the
//! outcomes a caller can act on, so callers match on them; the HTTP API maps
//! each to a status and code in one place (`api::error`). The messages of the
//! client's errors are written for API clients, who see them as they are; the
//! two server-side variants carry their cause as a `source` for the log, and
//! say nothing about it in their own message.

use std::borrow::Cow;
use std::fmt;

use crate::job::{JobId, StateName};
use crate::rules::{IdempotencyKey, WorkerId};

/// A boxed error from a dependency, kept opaque so that this crate's public
/// API does not change when a dependency does.
pub type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// What went wrong with an operation on jobs.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The request breaks one of the API's rules. `field` names the member,
    /// path segment or header at fault, as the client spelled it.
    #[error("{field}: {reason}")]
    Invalid {
        /// The member, path segment or header at fault.
        field: Cow<'static, str>,
        /// What is wrong with it, as a phrase: "must be from 1 to 20, not 0".
        reason: String,
    },

    /// There is no job with this id.
    #[error("job {0} not found")]
    NotFound(JobId),

    /// Only a queued job can be cancelled.
    #[error("job {id} is {state}: only a queued job can be cancelled")]
    NotCancellable {
        /// The job.
        id: JobId,
        /// The state it is in.
        state: StateName,
    },

    /// The worker does not hold a live lease on the job: someone else does,
    /// the lease expired, or the job is not running.
    #[error("worker {worker} does not hold a live lease on job {id}")]
    LeaseLost {
        /// The job.
        id: JobId,
        /// The worker that asked.
        worker: WorkerId,
    },

    /// An idempotency key was used again on the same queue with a different
    /// request.
    #[error("idempotency key {key} was used on this queue with a different request")]
    IdempotencyConflict {
        /// The key.
        key: IdempotencyKey,
    },

    /// The store did not answer in time. The same request may succeed later.
    #[error("the database did not answer in time")]
    Unavailable(#[source] BoxError),

    /// The store failed in a way the client can do nothing about.
    #[error("internal error")]
    Internal(#[source] BoxError),
}

impl Error {
    /// An [`Error::Invalid`] for `field`.
    pub fn invalid(field: impl Into<Cow<'static, str>>, reason: impl fmt::Display) -> Self {
        todo!("milestone 1: build Error::Invalid from the field and the reason's text")
    }

    /// Whether repeating the same request later may succeed.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        todo!("milestone 1: true for the variants a client may retry")
    }
}
