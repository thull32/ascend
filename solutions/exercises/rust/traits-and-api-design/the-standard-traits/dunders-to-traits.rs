use std::fmt;
use std::ops::Add;
use std::str::FromStr;

/// An amount of money, in cents. Ported from a Python class that had
/// `__str__`, `__add__` and a `from_str` classmethod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Money {
    cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseMoneyError {
    Empty,
    Invalid(String),
}

impl Money {
    /// Zero.
    pub fn new() -> Self {
        Money::default()
    }

    pub fn from_cents(cents: i64) -> Self {
        Money { cents }
    }

    pub fn cents(&self) -> i64 {
        self.cents
    }
}

/// Parses `"12.50"`, `"-3.05"` or `"7"`: dollars, then optionally two digits of cents.
impl FromStr for Money {
    type Err = ParseMoneyError;

    fn from_str(s: &str) -> Result<Money, ParseMoneyError> {
        let s = s.trim();
        if s.is_empty() {
            return Err(ParseMoneyError::Empty);
        }
        let invalid = || ParseMoneyError::Invalid(s.to_string());
        let (negative, digits) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s),
        };
        let (dollars, cents) = digits.split_once('.').unwrap_or((digits, "00"));
        if cents.len() != 2 || !cents.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        let dollars: i64 = dollars.parse().map_err(|_| invalid())?;
        let cents: i64 = cents.parse().map_err(|_| invalid())?;
        let total = dollars * 100 + cents;
        Ok(Money {
            cents: if negative { -total } else { total },
        })
    }
}

/// `$12.50`, `-$3.05`. `to_string()` comes with it.
impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.cents < 0 { "-" } else { "" };
        let abs = self.cents.unsigned_abs();
        write!(f, "{sign}${}.{:02}", abs / 100, abs % 100)
    }
}

impl Add for Money {
    type Output = Money;

    fn add(self, other: Money) -> Money {
        Money {
            cents: self.cents + other.cents,
        }
    }
}
