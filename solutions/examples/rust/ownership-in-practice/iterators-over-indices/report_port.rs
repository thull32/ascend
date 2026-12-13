pub fn spikes(samples: &Vec<u32>, threshold: u32) -> Vec<usize> {
    let mut result = Vec::new();
    for i in 1..samples.len() {
        if samples[i] > samples[i - 1] + threshold {
            result.push(i);
        }
    }
    result
}

pub fn moving_average(samples: &Vec<u32>, k: usize) -> Vec<f64> {
    let mut out = Vec::new();
    for i in 0..samples.len() - k + 1 {
        let mut sum = 0;
        for j in i..i + k {
            sum += samples[j];
        }
        out.push(sum as f64 / k as f64);
    }
    out
}

pub fn slowest_endpoint<'a>(endpoints: &Vec<&'a str>, latencies: &Vec<u32>) -> Option<&'a str> {
    let mut best: Option<usize> = None;
    for i in 0..endpoints.len() {
        if best.is_none() || latencies[i] > latencies[best.unwrap()] {
            best = Some(i);
        }
    }
    match best {
        Some(i) => Some(endpoints[i]),
        None => None,
    }
}

fn main() {
    let samples = vec![12, 14, 13, 95, 15, 16];
    println!("{:?}", spikes(&samples, 50));
    println!("{:?}", moving_average(&samples, 3));
    println!(
        "{:?}",
        slowest_endpoint(&vec!["/login", "/search", "/cart"], &vec![40, 210, 95])
    );
    println!("{:?}", moving_average(&samples, 10));
}
