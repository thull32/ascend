//! Retry policies for calls to flaky services.
#![warn(missing_docs)]

use std::time::Duration;

/// How long to wait before each retry: doubling from `base`, never above `cap`.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    base: Duration,
    cap: Duration,
}

impl Backoff {
    /// A policy that starts at `base` and never waits longer than `cap`.
    ///
    /// # Panics
    ///
    /// Panics if `base` is greater than `cap`.
    ///
    /// ```should_panic
    /// # use retry::Backoff;
    /// # use std::time::Duration;
    /// Backoff::new(Duration::from_secs(5), Duration::from_secs(1));
    /// ```
    #[must_use]
    pub fn new(base: Duration, cap: Duration) -> Self {
        assert!(base <= cap, "base must not exceed cap");
        Backoff { base, cap }
    }

    /// The wait before retry number `attempt` (0 is the first retry).
    ///
    /// ```
    /// # use retry::Backoff;
    /// # use std::time::Duration;
    /// let b = Backoff::new(Duration::from_millis(100), Duration::from_secs(1));
    /// assert_eq!(b.delay(0), Duration::from_millis(100));
    /// assert_eq!(b.delay(3), Duration::from_millis(800));
    /// assert_eq!(b.delay(10), Duration::from_secs(1)); // capped
    /// ```
    ///
    /// A `Backoff` is a value, not a timer: nothing here sleeps.
    ///
    /// ```compile_fail
    /// # use retry::Backoff;
    /// # use std::time::Duration;
    /// let b = Backoff::new(Duration::from_millis(100), Duration::from_secs(1));
    /// b.sleep(0); // there is no such method
    /// ```
    #[must_use]
    pub fn delay(&self, attempt: u32) -> Duration {
        let factor = 2u32.saturating_pow(attempt);
        self.base.saturating_mul(factor).min(self.cap)
    }
}

/// Calls `op` until it succeeds or `retries` retries have failed, sleeping
/// [`Backoff::delay`] between attempts.
///
/// # Errors
///
/// Returns the last error if every attempt fails.
///
/// ```no_run
/// # use retry::{Backoff, retry};
/// # use std::time::Duration;
/// let policy = Backoff::new(Duration::from_millis(100), Duration::from_secs(2));
/// let body = retry(policy, 5, || std::fs::read_to_string("/etc/flaky.conf"))?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn retry<T, E>(
    policy: Backoff,
    retries: u32,
    mut op: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    let mut attempt = 0;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if attempt >= retries => return Err(e),
            Err(_) => {
                std::thread::sleep(policy.delay(attempt));
                attempt += 1;
            }
        }
    }
}
