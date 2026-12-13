// aux: times the opening word count four ways (habit, scoped threads, rayon, sequential)
use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;

mod habit {
    use super::split_at_whitespace;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::thread;

    pub fn count_words(text: &str, threads: usize) -> HashMap<String, usize> {
        let counts = Arc::new(Mutex::new(HashMap::new()));
        let mut handles = Vec::new();
        for chunk in split_at_whitespace(text, threads) {
            let chunk = chunk.to_string(); // spawn wants 'static, so copy the input
            let counts = Arc::clone(&counts);
            handles.push(thread::spawn(move || {
                for word in chunk.split_whitespace() {
                    *counts
                        .lock()
                        .unwrap()
                        .entry(word.to_lowercase())
                        .or_insert(0) += 1;
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        Arc::try_unwrap(counts).unwrap().into_inner().unwrap()
    }
}

mod scoped {
    use super::{merge, split_at_whitespace};
    use std::collections::HashMap;
    use std::thread;

    fn count_chunk(chunk: &str) -> HashMap<String, usize> {
        let mut counts = HashMap::new();
        for word in chunk.split_whitespace() {
            *counts.entry(word.to_lowercase()).or_insert(0) += 1;
        }
        counts
    }

    pub fn count_words(text: &str, threads: usize) -> HashMap<String, usize> {
        let chunks = split_at_whitespace(text, threads);
        thread::scope(|s| {
            let handles: Vec<_> = chunks
                .iter()
                .map(|chunk| s.spawn(move || count_chunk(chunk)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("count_chunk should not panic"))
                .fold(HashMap::new(), merge)
        })
    }

    pub fn sequential(text: &str) -> HashMap<String, usize> {
        count_chunk(text)
    }
}

mod with_rayon {
    use super::{merge, split_at_whitespace};
    use rayon::prelude::*;
    use std::collections::HashMap;

    pub fn count_words(text: &str) -> HashMap<String, usize> {
        text.par_split_whitespace()
            .fold(HashMap::new, |mut counts, word| {
                *counts.entry(word.to_lowercase()).or_insert(0) += 1;
                counts
            })
            .reduce(HashMap::new, merge)
    }

    pub fn count_words_in_chunks(text: &str) -> HashMap<String, usize> {
        split_at_whitespace(text, 16)
            .par_iter()
            .map(|chunk| super::scoped::sequential(chunk))
            .reduce(HashMap::new, merge)
    }
}

fn merge(mut into: HashMap<String, usize>, from: HashMap<String, usize>) -> HashMap<String, usize> {
    for (word, n) in from {
        *into.entry(word).or_insert(0) += n;
    }
    into
}

/// Splits `text` into `n` pieces of about equal size, cutting only at whitespace.
fn split_at_whitespace(text: &str, n: usize) -> Vec<&str> {
    let mut pieces = Vec::with_capacity(n);
    let mut rest = text;
    for i in (1..n).rev() {
        let target = rest.len() / (i + 1);
        let cut = rest[target..]
            .find(char::is_whitespace)
            .map_or(rest.len(), |p| target + p);
        let (head, tail) = rest.split_at(cut);
        pieces.push(head);
        rest = tail;
    }
    pieces.push(rest);
    pieces
}

/// A deterministic pseudo-random text over a 5,000-word vocabulary.
fn text(words: usize) -> String {
    let vocab: Vec<String> = (0..5_000).map(|i| format!("Word{i}")).collect();
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut s = String::with_capacity(words * 9);
    for _ in 0..words {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.push_str(&vocab[(x % 5_000) as usize]);
        s.push(' ');
    }
    s
}

fn time<F: FnMut() -> HashMap<String, usize>>(label: &str, mut f: F) {
    let mut best = f64::MAX;
    let mut words = 0;
    for _ in 0..5 {
        let t = Instant::now();
        let m = black_box(f());
        best = best.min(t.elapsed().as_secs_f64());
        words = m.values().sum::<usize>();
    }
    println!("{label:<40} {:>7.1} ms  ({words} words)", best * 1e3);
}

fn main() {
    let text = text(2_000_000);
    println!("{:.1} MB of text", text.len() as f64 / 1e6);
    rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build_global()
        .unwrap();
    time("sequential", || scoped::sequential(&text));
    time("habit: Arc<Mutex<HashMap>>, 4 threads", || {
        habit::count_words(&text, 4)
    });
    time("habit: Arc<Mutex<HashMap>>, 8 threads", || {
        habit::count_words(&text, 8)
    });
    time("scoped threads, a map each, 4 threads", || {
        scoped::count_words(&text, 4)
    });
    time("rayon fold/reduce, 4 threads", || {
        with_rayon::count_words(&text)
    });
    time("rayon over 16 chunks, 4 threads", || {
        with_rayon::count_words_in_chunks(&text)
    });
}
