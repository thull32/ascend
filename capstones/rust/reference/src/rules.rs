//! The values a client chooses, each checked once, where it enters.
//!
//! Every rule of SPEC.md's "Names and limits" is a type here, built only
//! through `TryFrom` (parse, don't validate): a function that takes a
//! [`QueueName`] or a [`ClaimLimit`] never checks it again, and cannot be
//! handed one that breaks the rule. The types deserialize through the same
//! `TryFrom`, so a request body is checked as it is decoded.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Why a value breaks its rule, as a phrase such as "must be from 1 to 20,
/// not 0". It does not name the field: whoever read the value knows where it
/// came from, and says so (see [`crate::Error::invalid`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Violation(String);

fn out_of_range(min: i64, max: i64, got: i64) -> Violation {
    Violation(format!("must be from {min} to {max}, not {got}"))
}

/// The name of a queue: 1 to 63 of `a-z`, `0-9`, `_` and `-`, starting with a
/// letter or a digit.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct QueueName(String);

impl QueueName {
    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for QueueName {
    type Error = Violation;

    fn try_from(name: String) -> Result<Self, Violation> {
        let mut bytes = name.bytes();
        let first_ok = bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        let rest_ok =
            bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if first_ok && rest_ok && name.len() <= 63 {
            Ok(QueueName(name))
        } else {
            Err(Violation(format!(
                "{name:?} is not a queue name: use 1 to 63 of a-z, 0-9, _ and -, starting with a letter or digit"
            )))
        }
    }
}

impl FromStr for QueueName {
    type Err = Violation;

    fn from_str(s: &str) -> Result<Self, Violation> {
        QueueName::try_from(s.to_owned())
    }
}

impl From<QueueName> for String {
    fn from(name: QueueName) -> String {
        name.0
    }
}

impl fmt::Display for QueueName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The name a worker holds leases under: 1 to 128 bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WorkerId(String);

impl WorkerId {
    /// The longest a worker's name may be, in bytes.
    pub const MAX_LEN: usize = 128;

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for WorkerId {
    type Error = Violation;

    fn try_from(name: String) -> Result<Self, Violation> {
        if (1..=Self::MAX_LEN).contains(&name.len()) {
            Ok(WorkerId(name))
        } else {
            Err(Violation(format!(
                "must be 1 to {} bytes long",
                Self::MAX_LEN
            )))
        }
    }
}

impl FromStr for WorkerId {
    type Err = Violation;

    fn from_str(s: &str) -> Result<Self, Violation> {
        WorkerId::try_from(s.to_owned())
    }
}

impl From<WorkerId> for String {
    fn from(id: WorkerId) -> String {
        id.0
    }
}

impl fmt::Display for WorkerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The value of an `Idempotency-Key` header: 1 to 128 visible ASCII
/// characters. An empty header means no key, so it is not a key at all: see
/// [`IdempotencyKey::from_header`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// The longest a key may be.
    pub const MAX_LEN: usize = 128;

    /// Reads a header's raw bytes: `None` for an empty value, which the spec
    /// makes the same as no header.
    pub fn from_header(value: &[u8]) -> Result<Option<Self>, Violation> {
        if value.is_empty() {
            return Ok(None);
        }
        if value.len() > Self::MAX_LEN {
            return Err(Violation(format!(
                "must be at most {} characters long",
                Self::MAX_LEN
            )));
        }
        if !value.iter().all(|&b| (b'!'..=b'~').contains(&b)) {
            return Err(Violation(
                "must be visible ASCII characters only (no spaces)".into(),
            ));
        }
        // Visible ASCII is UTF-8, so this never takes the lossy path.
        Ok(Some(IdempotencyKey(
            String::from_utf8_lossy(value).into_owned(),
        )))
    }

    /// The key.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for IdempotencyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

/// Defines a newtype over an integer that holds only the values from `MIN` to
/// `MAX`, read from any JSON integer.
macro_rules! bounded_int {
    ($(#[$doc:meta])* $name:ident($int:ty), $min:literal ..= $max:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "i64", into = "i64")]
        pub struct $name($int);

        impl $name {
            /// The smallest value allowed.
            pub const MIN: $int = $min;
            /// The largest value allowed.
            pub const MAX: $int = $max;

            /// The value.
            #[must_use]
            pub const fn get(self) -> $int {
                self.0
            }
        }

        impl TryFrom<i64> for $name {
            type Error = Violation;

            fn try_from(n: i64) -> Result<Self, Violation> {
                <$int>::try_from(n)
                    .ok()
                    .filter(|v| (Self::MIN..=Self::MAX).contains(v))
                    .map($name)
                    .ok_or_else(|| out_of_range($min, $max, n))
            }
        }

        impl From<$name> for i64 {
            fn from(v: $name) -> i64 {
                v.0.into()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

bounded_int! {
    /// How many attempts a job gets: 1 to 20.
    MaxAttempts(u32), 1..=20
}

impl Default for MaxAttempts {
    /// Five attempts, as the spec says.
    fn default() -> Self {
        MaxAttempts(5)
    }
}

bounded_int! {
    /// A job's priority: -100 to 100, higher first.
    Priority(i32), -100..=100
}

#[allow(clippy::derivable_impls)] // the macro cannot derive it for one type
impl Default for Priority {
    /// Zero, as the spec says.
    fn default() -> Self {
        Priority(0)
    }
}

bounded_int! {
    /// How many jobs one claim may take: 1 to 100.
    ClaimLimit(u32), 1..=100
}

impl From<ClaimLimit> for usize {
    fn from(limit: ClaimLimit) -> usize {
        // At most 100, so it fits any usize.
        limit.0 as usize
    }
}

bounded_int! {
    /// How long a lease lasts, in seconds: 1 to 3600.
    LeaseSeconds(u32), 1..=3600
}

impl LeaseSeconds {
    /// The lease as a duration.
    #[must_use]
    pub fn duration(self) -> Duration {
        Duration::from_secs(self.0.into())
    }
}

/// The most a backoff can be, in units of its base.
pub const MAX_BACKOFF_FACTOR: u32 = 300;

/// How long a job waits after its `attempt`-th attempt fails: `base` doubled
/// for each attempt after the first, capped at 300 × `base`.
#[must_use]
pub fn backoff(attempt: u32, base: Duration) -> Duration {
    // 2^9 > 300, so the cap applies from the ninth doubling on; stopping the
    // shift there keeps it far from overflowing.
    let doublings = attempt.saturating_sub(1).min(9);
    base.saturating_mul(1 << doublings)
        .min(base.saturating_mul(MAX_BACKOFF_FACTOR))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_names() {
        for good in ["0", "a", "a_b-c", "orders", &"z".repeat(63)] {
            assert!(
                good.parse::<QueueName>().is_ok(),
                "{good:?} is a queue name"
            );
        }
        for bad in [
            "",
            "Upper",
            "-dash",
            "_under",
            "dot.ted",
            "sp ace",
            "café",
            &"a".repeat(64),
        ] {
            assert!(
                bad.parse::<QueueName>().is_err(),
                "{bad:?} is not a queue name"
            );
        }
    }

    #[test]
    fn worker_ids_are_1_to_128_bytes() {
        assert!("w".parse::<WorkerId>().is_ok());
        assert!("w".repeat(128).parse::<WorkerId>().is_ok());
        assert!("".parse::<WorkerId>().is_err());
        assert!("w".repeat(129).parse::<WorkerId>().is_err());
        // Bytes, not characters: 64 two-byte characters are 128 bytes.
        assert!("é".repeat(64).parse::<WorkerId>().is_ok());
        assert!("é".repeat(65).parse::<WorkerId>().is_err());
    }

    #[test]
    fn idempotency_keys() {
        assert_eq!(
            IdempotencyKey::from_header(b""),
            Ok(None),
            "empty means no key"
        );
        let key = IdempotencyKey::from_header(b"order-17").unwrap().unwrap();
        assert_eq!(key.as_str(), "order-17");
        assert!(
            IdempotencyKey::from_header("~".repeat(128).as_bytes())
                .unwrap()
                .is_some()
        );
        for bad in [
            &b"has space"[..],
            b"tab\there",
            "caf\u{e9}".as_bytes(),
            &[b'k'; 129],
        ] {
            assert!(IdempotencyKey::from_header(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bounded_integers() {
        assert_eq!(MaxAttempts::try_from(1).map(MaxAttempts::get), Ok(1));
        assert_eq!(MaxAttempts::try_from(20).map(MaxAttempts::get), Ok(20));
        assert_eq!(
            MaxAttempts::try_from(21),
            Err(Violation("must be from 1 to 20, not 21".into()))
        );
        assert!(MaxAttempts::try_from(0).is_err());
        assert!(
            MaxAttempts::try_from(-1).is_err(),
            "negative values do not wrap"
        );
        assert!(
            MaxAttempts::try_from(i64::from(u32::MAX) + 2).is_err(),
            "nor do large ones"
        );
        assert_eq!(MaxAttempts::default().get(), 5);
        assert!(Priority::try_from(-100).is_ok() && Priority::try_from(100).is_ok());
        assert!(Priority::try_from(-101).is_err() && Priority::try_from(101).is_err());
        assert!(ClaimLimit::try_from(0).is_err() && ClaimLimit::try_from(101).is_err());
        assert!(LeaseSeconds::try_from(0).is_err() && LeaseSeconds::try_from(3601).is_err());
        assert_eq!(
            LeaseSeconds::try_from(90).unwrap().duration(),
            Duration::from_secs(90)
        );
    }

    #[test]
    fn bounded_integers_deserialize_only_from_integers_in_range() {
        let ok: Priority = serde_json::from_str("-7").unwrap();
        assert_eq!(ok.get(), -7);
        for bad in ["101", "2.5", "\"5\"", "true", "null"] {
            assert!(
                serde_json::from_str::<Priority>(bad).is_err(),
                "{bad} is not a priority"
            );
        }
    }

    #[test]
    fn backoff_doubles_from_the_base_up_to_300_bases() {
        let base = Duration::from_millis(20);
        let got: Vec<_> = (1..=11).map(|n| backoff(n, base)).collect();
        let want: Vec<_> = [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300]
            .iter()
            .map(|&f| base * f)
            .collect();
        assert_eq!(got, want);
        assert_eq!(
            backoff(0, base),
            base,
            "attempt 0 cannot fail, but is not a panic"
        );
        assert_eq!(
            backoff(u32::MAX, Duration::from_secs(60)),
            Duration::from_hours(5)
        );
    }
}
