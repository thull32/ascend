/// Formats seconds as `1h2m3s`, leaving out zero parts (`0s` for zero).
pub fn format_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let mut out = String::new();
    if h > 0 {
        out += &format!("{h}h");
    }
    if m > 0 {
        out += &format!("{m}m");
    }
    if s > 0 || out.is_empty() {
        out += &format!("{s}s");
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    BadNumber,
    BadUnit(char),
    TooLarge,
}

/// Parses what `format_duration` writes, and `90s`-style input too.
pub fn parse_duration(text: &str) -> Result<u64, ParseError> {
    if text.is_empty() {
        return Err(ParseError::Empty);
    }
    let (mut total, mut digits) = (0u64, String::new());
    for c in text.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        let n: u64 = digits.parse().map_err(|_| ParseError::BadNumber)?;
        digits.clear();
        let unit = match c {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            other => return Err(ParseError::BadUnit(other)),
        };
        total = n
            .checked_mul(unit)
            .and_then(|part| total.checked_add(part))
            .ok_or(ParseError::TooLarge)?;
    }
    if !digits.is_empty() {
        return Err(ParseError::BadNumber);
    }
    Ok(total)
}

fn main() {
    println!("{}", format_duration(3725));
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn formatting_then_parsing_gives_back_the_input(secs in 0u64..1_000_000) {
            prop_assert_eq!(parse_duration(&format_duration(secs)), Ok(secs));
        }

        #[test]
        fn the_parser_never_panics(text in "[0-9]{1,20}[hms]") {
            let _ = parse_duration(&text);
        }
    }
}
