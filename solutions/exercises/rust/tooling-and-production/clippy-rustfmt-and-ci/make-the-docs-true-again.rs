use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum DurationError {
    /// The input was empty.
    Empty,
    /// The input ended with a number that has no unit, as in `"1h30"`.
    MissingUnit,
    /// A character that is neither a digit nor `h`, `m` or `s`.
    UnknownUnit(char),
}

/// Parses a duration written as whole numbers with units `h`, `m` and `s`,
/// such as `"1h30m"` or `"45s"`.
///
/// # Examples
///
/// ```
/// use exercise::{DurationError, parse_duration};
/// use std::time::Duration;
///
/// assert_eq!(parse_duration("1h30m"), Ok(Duration::from_secs(5_400)));
/// assert_eq!(parse_duration("2m5s"), Ok(Duration::from_secs(125)));
/// assert_eq!(parse_duration("90s"), Ok(Duration::from_secs(90)));
/// assert_eq!(parse_duration(""), Err(DurationError::Empty));
/// assert_eq!(parse_duration("1h30"), Err(DurationError::MissingUnit));
/// assert_eq!(parse_duration("3d"), Err(DurationError::UnknownUnit('d')));
/// ```
///
/// # Errors
///
/// Returns a [`DurationError`] saying what is wrong with `s`.
pub fn parse_duration(s: &str) -> Result<Duration, DurationError> {
    if s.is_empty() {
        return Err(DurationError::Empty);
    }
    let mut total = 0;
    let mut number = None;
    for c in s.chars() {
        if let Some(digit) = c.to_digit(10) {
            number = Some(number.unwrap_or(0) * 10 + u64::from(digit));
            continue;
        }
        let unit = match c {
            'h' => 3_600,
            'm' => 60,
            's' => 1,
            other => return Err(DurationError::UnknownUnit(other)),
        };
        total += number.take().unwrap_or(0) * unit;
    }
    if number.is_some() {
        return Err(DurationError::MissingUnit);
    }
    Ok(Duration::from_secs(total))
}
