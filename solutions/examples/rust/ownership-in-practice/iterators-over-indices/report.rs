pub fn spikes(samples: &[u32], threshold: u32) -> Vec<usize> {
    samples
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[1].saturating_sub(pair[0]) > threshold)
        .map(|(i, _)| i + 1)
        .collect()
}

pub fn moving_average(samples: &[u32], k: usize) -> Vec<f64> {
    if k == 0 {
        return Vec::new(); // `windows(0)` panics
    }
    samples
        .windows(k)
        .map(|window| f64::from(window.iter().sum::<u32>()) / k as f64)
        .collect()
}

pub fn slowest_endpoint<'a>(endpoints: &[&'a str], latencies: &[u32]) -> Option<&'a str> {
    endpoints
        .iter()
        .zip(latencies)
        .rev() // `max_by_key` keeps the last maximum; reversed, that is the first
        .max_by_key(|&(_, ms)| ms)
        .map(|(endpoint, _)| *endpoint)
}

fn main() {
    let samples = [12, 14, 13, 95, 15, 16];
    println!("{:?}", spikes(&samples, 50));
    println!("{:?}", moving_average(&samples, 3));
    println!(
        "{:?}",
        slowest_endpoint(&["/login", "/search", "/cart"], &[40, 210, 95])
    );
    println!("{:?}", moving_average(&samples, 10));
}
