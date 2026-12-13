use std::borrow::Cow;
use std::collections::HashMap;

pub struct Settings {
    values: HashMap<String, String>,
}

impl Settings {
    pub fn new(pairs: &[(&str, &str)]) -> Self {
        Settings {
            values: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    /// The value stored under `key`, or `default` when there is none.
    ///
    /// The result borrows from `self` or from `default`, never from `key`.
    pub fn get_or<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        match self.values.get(key) {
            Some(value) => value,
            None => default,
        }
    }
}

/// Tags are compared trimmed and lowercase. Almost every tag already is, and
/// those must come back without allocating.
pub fn normalise_tag(tag: &str) -> Cow<'_, str> {
    let trimmed = tag.trim();
    if trimmed.chars().any(char::is_uppercase) {
        Cow::Owned(trimmed.to_lowercase())
    } else {
        Cow::Borrowed(trimmed)
    }
}
