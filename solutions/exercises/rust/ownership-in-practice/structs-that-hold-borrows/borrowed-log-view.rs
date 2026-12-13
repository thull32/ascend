use std::collections::HashMap;

/// One log line, `LEVEL target: message`: a view into the line it was
/// parsed from, which it cannot outlive.
#[derive(Debug)]
pub struct Entry<'a> {
    pub level: &'a str,
    pub target: &'a str,
    pub message: &'a str,
}

pub fn parse(line: &str) -> Option<Entry<'_>> {
    let (level, rest) = line.split_once(' ')?;
    let (target, message) = rest.split_once(": ")?;
    Some(Entry {
        level,
        target,
        message,
    })
}

/// How many ERROR lines each target logged. The keys borrow from `log`.
pub fn errors_by_target(log: &str) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for entry in log.lines().filter_map(parse) {
        if entry.level == "ERROR" {
            *counts.entry(entry.target).or_insert(0) += 1;
        }
    }
    counts
}

/// The first error seen from a target. Owned: it outlives every chunk.
#[derive(Debug)]
pub struct Incident {
    pub target: String,
    pub first_message: String,
}

/// Lives in application state for the life of the process and is fed the
/// log one chunk at a time; each chunk is dropped after `ingest` returns.
#[derive(Debug, Default)]
pub struct Monitor {
    incidents: Vec<Incident>,
}

impl Monitor {
    pub fn ingest(&mut self, chunk: &str) {
        for entry in chunk.lines().filter_map(parse) {
            let known = self.incidents.iter().any(|i| i.target == entry.target);
            if entry.level == "ERROR" && !known {
                // The boundary between a short-lived view and long-lived
                // state: copy exactly what is kept.
                self.incidents.push(Incident {
                    target: entry.target.to_string(),
                    first_message: entry.message.to_string(),
                });
            }
        }
    }

    pub fn incidents(&self) -> &[Incident] {
        &self.incidents
    }
}
