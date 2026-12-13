// aux: measures an index-based tree against an Rc/Weak tree (build, walk to the root, drop)
use std::cell::RefCell;
use std::hint::black_box;
use std::rc::{Rc, Weak};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocs<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCS.load(Ordering::Relaxed);
    let v = f();
    (v, ALLOCS.load(Ordering::Relaxed) - before)
}

struct Node {
    parent: Option<u32>,
    children: Vec<u32>,
}

struct RcNode {
    parent: Weak<RefCell<RcNode>>,
    children: Vec<Rc<RefCell<RcNode>>>,
}

/// Parent of node i (i >= 1): a deterministic pseudo-random earlier node.
fn parent_of(i: u64) -> usize {
    (i.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) >> 33) as usize % i as usize
}

fn build_index(n: usize) -> Vec<Node> {
    let mut nodes = Vec::with_capacity(n);
    nodes.push(Node { parent: None, children: Vec::new() });
    for i in 1..n {
        let p = parent_of(i as u64);
        nodes.push(Node { parent: Some(p as u32), children: Vec::new() });
        nodes[p].children.push(i as u32);
    }
    nodes
}

fn depth_sum_index(nodes: &[Node]) -> u64 {
    let mut total = 0;
    for start in 0..nodes.len() {
        let mut cur = nodes[start].parent;
        while let Some(p) = cur {
            total += 1;
            cur = nodes[p as usize].parent;
        }
    }
    total
}

fn build_rc(n: usize) -> Vec<Rc<RefCell<RcNode>>> {
    let mut all: Vec<Rc<RefCell<RcNode>>> = Vec::with_capacity(n);
    all.push(Rc::new(RefCell::new(RcNode { parent: Weak::new(), children: Vec::new() })));
    for i in 1..n {
        let p = &all[parent_of(i as u64)];
        let child = Rc::new(RefCell::new(RcNode { parent: Rc::downgrade(p), children: Vec::new() }));
        p.borrow_mut().children.push(Rc::clone(&child));
        all.push(child);
    }
    all
}

fn depth_sum_rc(all: &[Rc<RefCell<RcNode>>]) -> u64 {
    let mut total = 0;
    for node in all {
        let mut cur = node.borrow().parent.upgrade();
        while let Some(p) = cur {
            total += 1;
            cur = p.borrow().parent.upgrade();
        }
    }
    total
}

fn best<T>(rounds: usize, mut f: impl FnMut() -> T) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..rounds {
        let t = Instant::now();
        black_box(f());
        best = best.min(t.elapsed().as_secs_f64());
    }
    best
}

fn best_drop<T>(rounds: usize, mut make: impl FnMut() -> T) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..rounds {
        let v = make();
        let t = Instant::now();
        drop(black_box(v));
        best = best.min(t.elapsed().as_secs_f64());
    }
    best
}

fn main() {
    println!("size_of Node = {}, RefCell<RcNode> = {}", size_of::<Node>(), size_of::<RefCell<RcNode>>());
    for n in [1_000usize, 100_000] {
        let (idx, a_idx) = allocs(|| build_index(n));
        let (rc, a_rc) = allocs(|| build_rc(n));
        assert_eq!(depth_sum_index(&idx), depth_sum_rc(&rc));
        let depths = depth_sum_index(&idx) as f64;
        let b_idx = best(7, || build_index(n));
        let b_rc = best(7, || build_rc(n));
        let w_idx = best(7, || depth_sum_index(&idx));
        let w_rc = best(7, || depth_sum_rc(&rc));
        let d_idx = best_drop(7, || build_index(n));
        let d_rc = best_drop(7, || build_rc(n));
        println!(
            "n={n}: build {:.1} vs {:.1} ns/node; walk {:.2} vs {:.2} ns/step ({} steps); drop {:.1} vs {:.1} ns/node; {a_idx} vs {a_rc} allocations",
            b_idx / n as f64 * 1e9,
            b_rc / n as f64 * 1e9,
            w_idx / depths * 1e9,
            w_rc / depths * 1e9,
            depths,
            d_idx / n as f64 * 1e9,
            d_rc / n as f64 * 1e9,
        );
    }
}
