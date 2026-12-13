/// The rate-limit state the Geo API reports in its response headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quota {
    limit: u32,
    remaining: u32,
    /// When the window resets, in Unix seconds.
    reset_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaError {
    /// The named header is absent.
    Missing(&'static str),
    /// The named header is present but is not a number.
    Invalid(&'static str),
}

const LIMIT: &str = "x-ratelimit-limit";
const REMAINING: &str = "x-ratelimit-remaining";
const RESET: &str = "x-ratelimit-reset";

impl Quota {
    /// Reads the quota from response headers, whose names are case-insensitive.
    ///
    /// # Errors
    ///
    /// [`QuotaError::Missing`] or [`QuotaError::Invalid`], naming the first
    /// header that is absent or not a number.
    pub fn from_headers(headers: &[(&str, &str)]) -> Result<Quota, QuotaError> {
        Ok(Quota {
            limit: header(headers, LIMIT)?,
            remaining: header(headers, REMAINING)?,
            reset_at: header(headers, RESET)?,
        })
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }

    pub fn remaining(&self) -> u32 {
        self.remaining
    }

    pub fn reset_at(&self) -> u64 {
        self.reset_at
    }

    pub fn is_exhausted(&self) -> bool {
        self.remaining == 0
    }

    /// Seconds to wait at time `now` before the next request, or `None` if it can go now.
    pub fn wait_secs(&self, now: u64) -> Option<u64> {
        if self.is_exhausted() {
            Some(self.reset_at.saturating_sub(now))
        } else {
            None
        }
    }

    /// The quota as one header value, for logs and for our own proxy:
    /// `limit=100, remaining=37, reset=1700000000`.
    pub fn to_header_value(&self) -> String {
        format!(
            "limit={}, remaining={}, reset={}",
            self.limit, self.remaining, self.reset_at
        )
    }
}

fn header<T: std::str::FromStr>(
    headers: &[(&str, &str)],
    name: &'static str,
) -> Result<T, QuotaError> {
    let (_, value) = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .ok_or(QuotaError::Missing(name))?;
    value.trim().parse().map_err(|_| QuotaError::Invalid(name))
}
