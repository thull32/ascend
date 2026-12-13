use std::collections::HashMap;

/// How a query term matches a word in a document. More modes (fuzzy,
/// phonetic) may be added in a minor release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Match {
    Exact,
    Prefix,
}

/// One search result. Plain data: callers read its fields, and new fields
/// (a snippet, the matched words) may be added in a minor release.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Hit {
    pub id: u64,
    pub score: u32,
}

/// An in-memory full-text index. Its representation is private, so it can
/// change (a sorted posting list, a trie) without a major release.
#[derive(Debug, Default)]
pub struct Index {
    /// Word -> the ids of the documents that contain it, each id once.
    postings: HashMap<String, Vec<u64>>,
    /// How many documents have been added.
    documents: usize,
}

impl Index {
    pub fn new() -> Self {
        Index::default()
    }

    pub fn add(&mut self, id: u64, text: &str) {
        for word in text.split_whitespace() {
            let ids = self.postings.entry(word.to_lowercase()).or_default();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        self.documents += 1;
    }

    pub fn len(&self) -> usize {
        self.documents
    }

    pub fn is_empty(&self) -> bool {
        self.documents == 0
    }

    /// Documents containing `term`, best first: the score is how many
    /// distinct words of the document matched.
    pub fn search(&self, term: &str, how: Match) -> Vec<Hit> {
        let term = term.to_lowercase();
        let mut scores: HashMap<u64, u32> = HashMap::new();
        for (word, ids) in &self.postings {
            let matched = match how {
                Match::Exact => *word == term,
                Match::Prefix => word.starts_with(&term),
            };
            if matched {
                for id in ids {
                    *scores.entry(*id).or_default() += 1;
                }
            }
        }
        let mut hits: Vec<Hit> = scores
            .into_iter()
            .map(|(id, score)| Hit { id, score })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(&b.id)));
        hits
    }
}
