// aux: measures what clone (plus drop) costs for String, Vec, HashMap, Rc, Arc, Arc<str> and bytes::Bytes at several sizes
use bytes::Bytes;
use std::collections::HashMap;
use std::hint::black_box;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

/// Best of five rounds, nanoseconds per clone-and-drop.
fn ns<T: Clone>(value: &T, iters: u32) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        for _ in 0..iters {
            black_box(black_box(value).clone());
        }
        best = best.min(t.elapsed().as_secs_f64() / iters as f64 * 1e9);
    }
    best
}

fn main() {
    for len in [16usize, 1024, 65_536] {
        let s = "x".repeat(len);
        let iters = if len > 4096 { 20_000 } else { 2_000_000 };
        let v: Vec<u8> = vec![7; len];
        let arc_str: Arc<str> = Arc::from(s.as_str());
        let bytes = Bytes::from(v.clone());
        println!(
            "{len:>6} bytes: String {:.1} ns, Vec<u8> {:.1} ns, Arc<str> {:.1} ns, Bytes {:.1} ns",
            ns(&s, iters),
            ns(&v, iters),
            ns(&arc_str, iters),
            ns(&bytes, iters),
        );
    }
    for entries in [10usize, 1000] {
        let map: HashMap<String, u64> = (0..entries as u64).map(|i| (format!("customer-{i}"), i)).collect();
        let iters = if entries > 100 { 2_000 } else { 200_000 };
        let arc_map = Arc::new(map.clone());
        let rc_map = Rc::new(map.clone());
        println!(
            "HashMap<String, u64> of {entries}: {:.0} ns; Rc of it {:.1} ns; Arc of it {:.1} ns",
            ns(&map, iters),
            ns(&rc_map, 2_000_000),
            ns(&arc_map, 2_000_000),
        );
    }
    let small: (u64, u32, bool) = (1, 2, true);
    println!("a 16-byte Copy tuple: {:.2} ns", ns(&small, 20_000_000));
}
