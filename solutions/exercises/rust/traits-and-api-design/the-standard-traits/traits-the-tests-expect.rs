use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};

/// A ticket label. Labels are case-insensitive ("Billing" and "billing" are one
/// label), but each keeps the spelling it was created with, for display.
#[derive(Debug, Clone)]
pub struct Tag(String);

impl PartialEq for Tag {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl Eq for Tag {}

/// Hashes exactly what `eq` compares: the ASCII-lowercased bytes.
impl Hash for Tag {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for byte in self.0.bytes() {
            state.write_u8(byte.to_ascii_lowercase());
        }
        state.write_u8(0xff); // ends the string, as `str`'s own `Hash` does
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for Tag {
    fn from(name: &str) -> Self {
        Tag(name.trim().to_string())
    }
}

/// How urgent a ticket is. Declared from least to most urgent, because the
/// derived `Ord` follows declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Urgent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub id: u32,
    pub title: String,
    pub priority: Priority,
    pub tags: Vec<Tag>,
}

impl Ticket {
    /// A new ticket, at normal priority, with no tags.
    pub fn new(id: u32, title: &str) -> Self {
        Ticket {
            id,
            title: title.to_string(),
            priority: Priority::default(),
            tags: Vec::new(),
        }
    }

    pub fn tagged(mut self, tag: &str) -> Self {
        self.tags.push(tag.into());
        self
    }
}

/// How many tickets carry each tag.
pub fn tag_counts(tickets: &[Ticket]) -> HashMap<Tag, usize> {
    let mut counts = HashMap::new();
    for ticket in tickets {
        for tag in &ticket.tags {
            *counts.entry(tag.clone()).or_insert(0) += 1;
        }
    }
    counts
}
