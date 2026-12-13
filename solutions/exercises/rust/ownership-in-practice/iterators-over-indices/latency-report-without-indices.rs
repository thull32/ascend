use std::collections::HashMap;

pub struct Request {
    pub endpoint: String,
    pub ms: u32,
}

/// Positions where latency rose by more than `threshold` ms over the previous sample.
pub fn spikes(samples: &[u32], threshold: u32) -> Vec<usize> {
    samples
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[1].saturating_sub(pair[0]) > threshold)
        .map(|(i, _)| i + 1)
        .collect()
}

/// The mean of every run of `k` consecutive samples. Empty when `k` is 0 or
/// larger than the number of samples.
pub fn moving_average(samples: &[u32], k: usize) -> Vec<f64> {
    if k == 0 {
        return Vec::new(); // `windows(0)` panics
    }
    samples
        .windows(k)
        .map(|window| window.iter().map(|&ms| u64::from(ms)).sum::<u64>() as f64 / k as f64)
        .collect()
}

/// Total milliseconds spent in each endpoint.
pub fn total_by_endpoint(requests: &[Request]) -> HashMap<&str, u64> {
    let mut totals = HashMap::new();
    for request in requests {
        *totals.entry(request.endpoint.as_str()).or_insert(0) += u64::from(request.ms);
    }
    totals
}

/// The first request slower than `limit`, with its position.
pub fn first_over(requests: &[Request], limit: u32) -> Option<(usize, &Request)> {
    requests.iter().enumerate().find(|(_, r)| r.ms > limit)
}

/// Parses lines of `endpoint ms`. A malformed line fails the whole report
/// with its 1-based line number.
pub fn parse(text: &str) -> Result<Vec<Request>, usize> {
    text.lines()
        .enumerate()
        .map(|(i, line)| {
            let (endpoint, ms) = line.split_once(' ').ok_or(i + 1)?;
            let ms = ms.parse().map_err(|_| i + 1)?;
            Ok(Request {
                endpoint: endpoint.to_string(),
                ms,
            })
        })
        .collect()
}
