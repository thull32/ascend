use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    /// `max_attempts` was zero: the request would never be sent.
    ZeroAttempts,
    /// `base_delay` was longer than `max_delay`.
    BaseExceedsCap,
}

/// How the client retries a request that was rate-limited: exponential
/// backoff from `base_delay`, capped at `max_delay`.
#[derive(Debug, Clone, PartialEq, Eq)]
///
/// The fields are private: `build` checks them, and nothing else may change them.
pub struct RetryPolicy {
    max_attempts: u32,
    base_delay: Duration,
    max_delay: Duration,
}

impl RetryPolicy {
    pub fn builder() -> RetryPolicyBuilder {
        RetryPolicyBuilder {
            max_attempts: 3,
            base_delay: Duration::from_millis(200),
            max_delay: Duration::from_secs(5),
        }
    }

    #[must_use]
    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    #[must_use]
    pub fn base_delay(&self) -> Duration {
        self.base_delay
    }

    #[must_use]
    pub fn max_delay(&self) -> Duration {
        self.max_delay
    }

    /// The pause before retry number `retry` (1 for the first retry), or
    /// `None` when the attempts are used up.
    #[must_use]
    pub fn delay_for(&self, retry: u32) -> Option<Duration> {
        if retry == 0 || retry >= self.max_attempts {
            return None;
        }
        let factor = 2u32.saturating_pow(retry - 1);
        Some(self.base_delay.saturating_mul(factor).min(self.max_delay))
    }
}

/// Configures a [`RetryPolicy`]. Created by [`RetryPolicy::builder`].
#[must_use = "a builder does nothing until you call `build`"]
#[derive(Debug, Clone)]
pub struct RetryPolicyBuilder {
    max_attempts: u32,
    base_delay: Duration,
    max_delay: Duration,
}

impl RetryPolicyBuilder {
    pub fn max_attempts(mut self, attempts: u32) -> Self {
        self.max_attempts = attempts;
        self
    }

    pub fn base_delay(mut self, delay: Duration) -> Self {
        self.base_delay = delay;
        self
    }

    pub fn max_delay(mut self, delay: Duration) -> Self {
        self.max_delay = delay;
        self
    }

    /// Checks the settings and builds the policy.
    ///
    /// # Errors
    ///
    /// [`PolicyError::ZeroAttempts`] if `max_attempts` is zero, and
    /// [`PolicyError::BaseExceedsCap`] if `base_delay` is longer than `max_delay`.
    pub fn build(self) -> Result<RetryPolicy, PolicyError> {
        if self.max_attempts == 0 {
            return Err(PolicyError::ZeroAttempts);
        }
        if self.base_delay > self.max_delay {
            return Err(PolicyError::BaseExceedsCap);
        }
        Ok(RetryPolicy {
            max_attempts: self.max_attempts,
            base_delay: self.base_delay,
            max_delay: self.max_delay,
        })
    }
}
