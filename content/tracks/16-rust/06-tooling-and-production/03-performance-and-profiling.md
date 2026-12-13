---
slug: performance-and-profiling
title: "Performance and profiling: measure first, then remove allocations, bounds checks and hashing costs"
description: Work a slow Rust function from benchmark to profile to fix the way performance engineers do, with release profiles priced in build time, benchmarks that do not lie, perf and flame graphs, a counting allocator, bounds checks read in the assembly, and every number measured on one machine.
minutes: 45
difficulty: hard
tags: [rust, performance, profiling, benchmarking, criterion, allocation, flamegraph, languages]
---
In Python, the answer to "this is slow" is usually "move it out of Python": numpy, a C extension, a Rust extension through PyO3. The interpreter is the cost, so the fix is to spend less time in it. Rust has no interpreter to leave. The code is already compiled to machine code, most of it is already fast, and performance work becomes a search for the few places where it is not.

Here is the kind of function where that search starts. It summarises an access log (`2026-12-01T10:15:23Z GET /api/lessons 200 5123 12.50`: timestamp, method, path, status, bytes, milliseconds) per endpoint, and it is a faithful transliteration of the Python a team would write first:

```rust
/// Step 0: the transliterated Python.
pub fn summarize_v0(log: &str) -> Vec<(String, Stats)> {
    let mut stats: HashMap<String, Stats> = HashMap::new();
    for line in log.lines().map(|l| l.to_string()) {
        let fields: Vec<String> = line.split_whitespace().map(|s| s.to_string()).collect();
        if fields.len() != 6 {
            continue;
        }
        let key = format!("{} {}", fields[1], fields[2]);
        let status: u16 = fields[3].parse().unwrap_or(0);
        let bytes: u64 = fields[4].parse().unwrap_or(0);
        let ms: f64 = fields[5].parse().unwrap_or(0.0);
        stats.entry(key).or_default().add(status, bytes, ms);
    }
    let mut out: Vec<(String, Stats)> = stats.into_iter().collect();
    out.sort_by(|a, b| b.1.requests.cmp(&a.1.requests).then(a.0.cmp(&b.0)));
    out
}
```

It is correct, and on 80,000 lines (4.5 MB) it takes about 17 ms in a release build. Whether that is slow depends on how often it runs. Suppose it runs on every request to an admin dashboard, and someone has asked you to make it faster. The habit from Python is to guess: "parsing floats is slow", "use a faster hash map". A reviewer asks for something else.

1. **What is the number, and how was it measured?** A claim about speed needs a benchmark that reproduces it.
2. **Where does the time go?** A profile, before any change.
3. **One change at a time,** each re-measured, so you know which one helped.
4. **And at a glance:** `l.to_string()`, a `Vec<String>` and `format!` on every line are eleven trips to the allocator per line. That is a hypothesis, not yet a fact.

## The discipline: measure, then change one thing

The loop is the one the [profiling and measurement lesson](/learn/systems/performance-engineering/profiling-and-measurement) teaches for any language: state a hypothesis, write a benchmark that reproduces the problem, profile to find where the time goes, make one change, measure again, and stop when the target is met. The [benchmarking reality lesson](/learn/foundations/complexity/benchmarking-reality) and [benchmarking pitfalls](/learn/systems/performance-engineering/benchmarking-pitfalls) cover warm-up, noise and statistics. This lesson is about what is specific to Rust: the build profiles, the tools, and the costs that a Rust profile tends to show. The canon is Nicholas Nethercote's [The Rust Performance Book](https://nnethercote.github.io/perf-book/), whose chapters are cited by name below.

Every number in this lesson was measured on a 32-thread Ryzen 9 9950X3D under WSL2 with Rust 1.98.1, on a machine shared with other work. Timings are the median of 15 runs, with the process pinned to one core (`taskset -c 7`), repeated three times; where a number moved between repeats, the range is given.

## Debug and release are different programs

The first question about any slow Rust code is how it was built. `cargo build` uses the `dev` profile: `opt-level = 0`, debug assertions and overflow checks on. `cargo build --release` uses `opt-level = 3` with both off. The Rust Performance Book's "Build Configuration" chapter says "10-100x speedups over dev builds are common". On this machine:

| Code | `dev` | `release` | Ratio |
|---|---|---|---|
| `summarize_v0` on 80,000 lines | 141 to 143 ms | 16.8 to 17.6 ms | about 8× |
| The final version of the same function | 31.6 to 34.1 ms | 6.0 to 6.1 ms | about 5.5× |
| Sum of squares over 10 million `u32`s | 35.1 ms | 1.07 to 1.11 ms | about 32× |

The ratio depends on where the time goes. A numeric loop is all your own code, and the optimiser turns it into vectorised instructions with no overflow checks; the log summary spends much of its time in the standard library, which ships precompiled with optimisations, so a debug build of your code still calls optimised `memchr` and float parsing. Either way, a benchmark or a profile of a debug build measures the wrong program. "It was slow in my test" often means "my test was a debug build".

## Release profiles, priced

A profile in `Cargo.toml` sets how a build is optimised. The settings that matter for speed and size:

| Setting | What it does | Typical choice |
|---|---|---|
| `opt-level` | 0 to 3, or `"s"`/`"z"` for size | 3 for speed (the release default) |
| `lto` | Link-time optimisation across crates. `false` (the default) is "thin local" LTO within each crate; `"thin"` is cross-crate and parallel; `"fat"` (or `true`) is cross-crate and serial | `"thin"` for services |
| `codegen-units` | How many pieces a crate is split into for parallel code generation (16 in release) | 1 for the last few percent |
| `panic` | `"unwind"` or `"abort"`; the [shipping lesson](/learn/rust/tooling-and-production/shipping-binaries) covers the trade | per binary |
| `debug` | Debug information; `"line-tables-only"` is enough for profilers and backtraces | on in a profiling profile |
| `strip` | Remove symbols (`true` means `"symbols"`) from the binary | `true` for shipped images |

This repository's release profile:

```toml repo:Cargo.toml
[profile.release]
lto = "thin"
codegen-units = 1
opt-level = 3
strip = true
```

The Cargo Book's "Profiles" chapter says thin LTO takes "substantially less time" than fat LTO while achieving similar gains, and the Performance Book puts LTO's runtime gain at 10 to 20% or more, depending on the program. The cost is build time, which is easy to measure. The small axum server from the [workspaces lesson](/learn/rust/tooling-and-production/cargo-workspaces-and-features), built with `-j4`, two runs each:

| Release profile | Cold build | Rebuild after a one-line change in a library crate | Binary |
|---|---|---|---|
| Default | 9.2 to 9.8 s | 1.4 to 1.5 s | 2.23 MB |
| `lto = "thin"`, `codegen-units = 1` | not measured alone | 4.0 to 4.4 s | 1.75 MB |
| The same plus `strip = true` (this repository's) | 10.8 to 11.0 s | not measured | 1.32 MB |
| `lto = "fat"`, `codegen-units = 1` | 14.5 to 16.7 s | 8.8 to 9.4 s | 1.54 MB |

The cold build barely moves; the incremental rebuild triples, because cross-crate LTO redoes optimisation over the whole program at link time. That is why these settings belong in the release profile that CI and Docker build, not in the profile you iterate with. What they bought at run time for the log summary was close to nothing: fat LTO with one codegen unit ran the final version in 5.8 ms against 6.0 to 6.4 ms, inside this machine's noise, because all the hot code already sat in one crate where the optimiser could see it. LTO pays when hot paths cross crate boundaries; measure before assuming it helps you.

## Benchmarks that do not lie

The first benchmark everyone writes is a loop around `Instant::now()`. The optimiser reads it too:

```rust
use std::hint::black_box;
use std::time::Instant;

fn checksum(data: &[u8]) -> u64 {
    data.iter()
        .fold(0u64, |h, &b| h.wrapping_mul(31).wrapping_add(u64::from(b)))
}

fn main() {
    let data = vec![7u8; 1_000_000];

    let start = Instant::now();
    for _ in 0..100 {
        checksum(&data);
    }
    println!("without black_box: {:?} per call", start.elapsed() / 100);

    let start = Instant::now();
    for _ in 0..100 {
        black_box(checksum(black_box(&data)));
    }
    println!("with black_box:    {:?} per call", start.elapsed() / 100);
}
```

```text
without black_box: 0ns per call
with black_box:    550.292µs per call
```

In release, the first loop's result is unused and `checksum` has no side effects, so the compiler deleted the loop. `std::hint::black_box` (stable since Rust 1.66) is an identity function the optimiser must treat as opaque: it cannot see what happens to the value, so it cannot delete the work or precompute it from a constant input. Wrap inputs and outputs in it, and nothing else.

A hand-rolled loop still leaves warm-up, outliers and statistics to you. **criterion** handles them: it warms up, picks an iteration count, collects 100 samples, reports a confidence interval, and on the next run compares against the saved baseline. The log summary under criterion 0.8.2:

```text
summarize/v0_transliterated
                        time:   [17.423 ms 17.853 ms 18.335 ms]
Found 17 outliers among 100 measurements (17.00%)
  9 (9.00%) high mild
  8 (8.00%) high severe
summarize/v4_borrowed   time:   [7.2118 ms 7.4407 ms 7.6782 ms]
```

The three times are the lower bound, estimate and upper bound of the mean. Then the honest part. The same benchmark, run twice more without changing a line of code, while other work ran on this machine and without pinning to a core:

```text
summarize/v0_transliterated
                        time:   [20.306 ms 21.303 ms 22.335 ms]
                        change: [+12.636% +19.322% +26.193%] (p = 0.00 < 0.05)
                        Performance has regressed.
```

```text
summarize/v0_transliterated
                        time:   [16.804 ms 16.930 ms 17.094 ms]
                        change: [−24.312% −20.528% −16.476%] (p = 0.00 < 0.05)
                        Performance has improved.
```

A 19% "regression" and a 20% "improvement", both statistically significant, from identical code. The statistics are right about the samples; the samples were measuring the machine. What controlled it here: pinning to one core, comparing variants within one process run rather than across runs, repeating whole runs and trusting only what repeats, and treating differences under 5 to 10% as noise on a shared machine. In CI, the same problem is worse (shared runners, different hardware per run), so teams either benchmark on dedicated machines, compare base and branch in the same job, or count instructions instead of time, which the Performance Book's "Benchmarking" chapter suggests for lower variance. **divan** is the newer alternative to criterion, with attribute-based benchmarks (`#[divan::bench]`) and allocation counting built in.

## Profiling: where the time actually goes

A sampling profiler interrupts the program a few thousand times a second and records the call stack each time; functions that appear in many samples are where the time goes. On Linux the tools are `perf`, `samply` (which records with the same kernel interface and opens the result in the Firefox Profiler) and `cargo flamegraph` (which wraps `perf` and draws a flame graph). On this machine, under WSL2, `kernel.perf_event_paranoid` is 2 and there is no root: samply refused to run and asked for the setting to be lowered to 1. `perf` itself, extracted from Ubuntu's `linux-tools` package into a scratch directory, could profile user-space code with user-only events:

```bash
RUSTFLAGS="-C force-frame-pointers=yes" cargo build --release
perf record -e cpu-clock:u -F 4999 --user-callchains -g ./target/release/perf v0
perf report --no-children --stdio | rustfilt
```

Two settings make a profile readable. The release profile needs `debug = "line-tables-only"` (or more) so the profiler can map addresses to functions and lines, and frame pointers (`-C force-frame-pointers=yes`), which the compiler otherwise omits, so `perf` can walk the stack (the Performance Book's "Profiling" chapter covers both). `rustfilt` turns Rust's mangled symbol names back into paths. The top of the profile for `summarize_v0`, trimmed to its first entries:

```text
    17.81%  perf     perf                  [.] <core::iter::adapters::map::Map<core::str::iter::SplitWhitespace, perf::summarize_v0::{closure#1}> as c
     7.44%  perf     perf                  [.] core::slice::memchr::memchr_aligned
     5.80%  perf     perf                  [.] perf::summarize_v0
     4.80%  perf     libc.so.6             [.] cfree
     4.75%  perf     perf                  [.] __rustc::__rust_no_alloc_shim_is_unstable_v2
     4.51%  perf     libc.so.6             [.] malloc
```

The first line is the `split_whitespace().map(|s| s.to_string())` closure, with the copy into each new `String` inlined into it: inlining is why a profile shows fewer, larger functions than your source has. A **flame graph** (`perf script | inferno-collapse-perf | inferno-flamegraph > flame.svg`, the pipeline `cargo flamegraph` automates) draws every sampled stack as a tower: width is the share of samples, height is call depth, colour means nothing. Read it by looking for wide plateaus near the top, then follow them down to your own frame. Summed over every stack beneath `summarize_v0`, the profile said:

| Share of samples under the function | v0 | v2 (borrowed keys) | v4 (final) |
|---|---|---|---|
| Allocator (`malloc`, `free`, `realloc`) | 33% | 0% | 0% |
| `format!` machinery | 18% | 0% | 0% |
| Splitting fields | 44% | 33% | 17% |
| Finding line ends (`memchr`) | 8% | 14% | 21% |
| Hashing | 4% | 21% | 20% |
| Parsing numbers (float, integer) | 6% | 9% | 9% |

(Categories overlap where one stack contains both, such as an allocation inside the splitting closure.) The hypothesis was right: a third of the time was the allocator. The common Python-side guess, float parsing, was 2%.

## Allocation, the usual first win

Counting allocations needs no profiler: a global allocator that wraps the system one and counts calls, about twenty lines (the counting allocators in earlier lessons of this track are the same idea):

```rust
struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;
```

Read the counter before and after the call. For allocation profiles with call sites, sizes and lifetimes, `dhat` (the `dhat` crate, a Rust port of Valgrind's DHAT) is the tool the Performance Book's "Heap Allocations" chapter recommends; it notes that each allocation and deallocation typically takes a global lock and may make a system call.

The worked example, one change at a time:

| Step | Change | Allocator calls per line | Time (80,000 lines) |
|---|---|---|---|
| v0 | The transliteration above | 11.0 | 16.8 to 17.6 ms |
| v1 | Borrow each line and its fields (`&str` from `split_whitespace`, no `Vec`); the key is still `format!` | 2.0 | 10.6 to 11.0 ms |
| v2 | Key the map by `(&str, &str)` borrowed from the log; build owned strings only for the 16 output rows | 0.0 | 7.3 to 7.7 ms |
| v3 | Replace the default SipHash with FxHash (below) | 0.0 | 6.8 to 7.2 ms |
| v4 | Split on the single ASCII space the format uses, `split(' ')`, instead of Unicode whitespace | 0.0 | 6.0 to 7.0 ms |

From 17 ms to 6 ms, 2.8 times faster, with no `unsafe`, no new dependency and a shorter function. v1's two calls per line are both `format!`: one allocation for the `String`, and one reallocation when its capacity estimate fell short. The step from v1 to v2 is the idiom of the [borrowing in signatures](/learn/rust/ownership-in-practice/borrowing-in-signatures) and [structs that hold borrows](/learn/rust/ownership-in-practice/structs-that-hold-borrows) lessons: the map lives no longer than the input, so it can borrow its keys from the input:

```rust
/// Step 2: the map borrows its keys from the log; owned strings only at the end.
pub fn summarize_v2(log: &str) -> Vec<(String, Stats)> {
    let mut stats: HashMap<(&str, &str), Stats> = HashMap::new();
    for line in log.lines() {
        let mut fields = line.split_whitespace().skip(1); // the timestamp
        let (Some(method), Some(path), Some(status), Some(bytes), Some(ms), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
```

v4 is a judgement, not a free win: `split(' ')` treats two spaces as an empty field, so it is right only because the log's writer guarantees single spaces. The same chapter's other advice applies whenever a profile shows the allocator:

- **Reuse buffers.** A `String` or `Vec` declared outside the loop and `clear()`ed each iteration keeps its capacity. `BufRead::lines` allocates a `String` per line; `read_line` into one reused buffer does not.
- **`with_capacity`** when the size is known: a `Vec` grows through capacities 4, 8, 16, …, reallocating and copying each time.
- **Small collections on the stack**: `SmallVec` keeps a few elements inline and spills to the heap; `ArrayVec` has a fixed maximum and never allocates.
- **`Cow<str>`** for values that are usually borrowed and occasionally owned (an unescaped string that needs unescaping only sometimes).
- **No `format!` in hot paths**: write into a reused buffer with `write!`, or keep the pieces separate as v2 does.
- **`Box<dyn Trait>`** costs an allocation per object and an indirect call; the [traits lesson](/learn/rust/traits-and-api-design/traits-generics-and-dyn) measured the call at about 1.0 ns against 0.42 ns for an inlined generic. It matters in a hot loop over many small objects and almost nowhere else.

## The CPU side

### Bounds checks, read in the assembly

Indexing a slice checks the index. The [iterators lesson](/learn/rust/ownership-in-practice/iterators-over-indices) measured that LLVM removes or hoists the check in simple loops. The case it cannot handle is a data-dependent index, such as a histogram:

```rust
#[inline(never)]
pub fn histogram_slice(data: &[u8], counts: &mut [u64]) {
    for &b in data {
        counts[usize::from(b)] += 1;
    }
}

#[inline(never)]
pub fn histogram_asserted(data: &[u8], counts: &mut [u64]) {
    assert!(counts.len() >= 256);
    for &b in data {
        counts[usize::from(b)] += 1;
    }
}

#[inline(never)]
pub fn histogram_array(data: &[u8], counts: &mut [u64; 256]) {
    for &b in data {
        counts[usize::from(b)] += 1;
    }
}
```

`cargo rustc --release -- --emit asm -C codegen-units=1` writes the assembly to `target/release/deps/*.s` (the `cargo-show-asm` subcommand, `cargo asm`, prints one function at a time). In it, `histogram_slice` is a 16-instruction loop that compares every byte against the slice's length before the increment. `histogram_asserted` checks once, at the `assert!`: after it, any `u8` is provably below the length, the per-element check disappears, and the loop is unrolled. `histogram_array` has no check at all, because the type says the length is 256. Over 10 million random bytes: 2.0 ms for the slice version, 1.6 ms for both others, three runs agreeing within 0.05 ms. The `#[inline(never)]` is only there to keep each function as its own symbol in the assembly: without it, rustc 1.98 treated one of these small functions as inlinable across crates and emitted no code for it in the library at all.

The idioms that remove checks, from the Performance Book's "Bounds Checks" chapter: iterate instead of indexing; reslice once before the loop (`let b = &b[..a.len()];`) so the optimiser knows both lengths; assert the length up front; use a fixed-size array type when the size is fixed; process in `chunks_exact(n)`, whose chunks have a known length, with the remainder handled after. The book lists `get_unchecked` "as a last resort", and in practice it is almost never needed: an `assert!` or a reslice gets the same code, keeps the panic if your reasoning is wrong, and needs no `unsafe` (whose obligations the [unsafe and FFI lesson](/learn/rust/tooling-and-production/unsafe-and-ffi) spells out).

### Inlining

A function call is cheap; what inlining buys is the optimisation it enables afterwards (constant propagation, bounds-check removal, vectorisation across the caller's loop). Within a crate, LLVM decides. Across crates, a non-generic function's body is normally available to the caller only if it is marked `#[inline]` or the build uses LTO; generic functions are instantiated in the caller and can always be inlined. So libraries mark small public non-generic functions `#[inline]` (`Option::is_some` and the slice accessors in the standard library are), applications rarely need to. `#[inline(always)]` overrides the heuristics and is usually a mistake outside measured hot paths; `#[cold]` on an error-handling function tells the compiler it is rarely called, which keeps it out of the hot path's instruction cache. The Performance Book's "Inlining" chapter adds the rule that matters most: measure after adding any of them, because the effects are unpredictable.

### Data layout, hashing and the rest

```rust
use std::mem::size_of;

#[expect(dead_code, reason = "only the layout matters here")]
struct Event {
    kind: u8,
    timestamp: u64,
    retries: u8,
    user: u32,
}

#[expect(dead_code, reason = "only the layout matters here")]
#[repr(C)]
struct EventC {
    kind: u8,
    timestamp: u64,
    retries: u8,
    user: u32,
}

async fn tick() {}

async fn holds_buffer() -> usize {
    let buf = [0u8; 16 * 1024];
    tick().await;
    buf.len()
}

async fn drops_buffer() -> usize {
    let len = {
        let buf = [0u8; 16 * 1024];
        buf.len()
    };
    tick().await;
    len
}

fn main() {
    println!("Event: {} bytes, EventC: {} bytes", size_of::<Event>(), size_of::<EventC>());
    println!("Option<Box<Event>>: {} bytes", size_of::<Option<Box<Event>>>());
    println!("holds_buffer future: {} bytes", size_of_val(&holds_buffer()));
    println!("drops_buffer future: {} bytes", size_of_val(&drops_buffer()));
}
```

```text
Event: 16 bytes, EventC: 24 bytes
Option<Box<Event>>: 8 bytes
holds_buffer future: 16386 bytes
drops_buffer future: 16 bytes
```

**Layout.** Rust reorders struct fields to minimise padding unless you ask for `#[repr(C)]`, so `Event` is 16 bytes and the C-ordered copy is 24. Size matters when there are millions of values: more per cache line, fewer cache misses (the [CPU caches lesson](/learn/systems/performance-engineering/cpu-caches-and-memory-layout) and the [memory hierarchy lesson](/learn/foundations/complexity/space-complexity-and-memory-hierarchy) explain why). The same reasoning gives two habits from the Performance Book's "Type Sizes" chapter: store indices as `u32` rather than `usize` or pointers when four billion is enough (an arena of nodes linked by `u32` is half the size of one linked by references), and box the rare large variant of an enum. Splitting an array of structs into a struct of arrays (one `Vec` per field) helps when a hot loop reads one field of every element; it is a larger refactor, so profile first.

**Hashing.** `HashMap`'s default hasher is SipHash 1-3, keyed randomly per map, which resists HashDoS: an attacker who controls keys cannot force collisions (the [hash functions lesson](/learn/data-structures/hashing/hash-functions) shows what flooding does). It is also slow for short keys. Where keys do not come from an attacker, FxHash (the `rustc-hash` crate, a rotate, xor and multiply per word) is the usual replacement, and `ahash` uses AES instructions where available; the Performance Book's "Hashing" chapter says FxHash has outperformed every other hasher inside rustc. In the worked example, swapping SipHash for a twenty-line FxHash took 7.3 to 7.7 ms down to 6.8 to 7.2 ms. Request paths in a log written by your own server are fine; keys taken from an untrusted request body are not.

**SIMD.** LLVM auto-vectorises simple loops on its own: the sum of squares above, and dot products written for this lesson both with indices and with `zip`, compiled to packed operations (several elements per instruction) with no hint. Explicit SIMD means `std::arch` intrinsics, which are `unsafe` and per-architecture; portable `std::simd` is still unstable (rustc 1.98.1 rejects it with E0658). Write the loop so the compiler can vectorise it (slices, no data-dependent exits), check the assembly, and reach for intrinsics only when a profile says that loop is the program.

**PGO and BOLT** optimise a binary using a profile of its own production run, for gains the Performance Book puts at 10% or more; they are worth a build pipeline only for large, CPU-bound programs (the Rust compiler itself is built this way).

**Async.** An `async fn` compiles to a state machine whose size is the largest set of variables alive across any `.await`. Above, a 16 KB buffer held across `tick().await` makes a 16 KB future, copied whenever the future is moved and allocated by every `tokio::spawn` of it; the same buffer dropped before the await costs nothing. Keep large values out of scope at await points, box a large future you store (`Box::pin`), and remember that a `Box<dyn Future>` is an allocation per call. The [async mental model lesson](/learn/rust/concurrency-and-async/the-async-mental-model) explains the state machine, and [async traits and lifetimes](/learn/rust/concurrency-and-async/async-traits-and-lifetimes) the boxing.

### When to stop

When the target is met. The log summary went from 17 ms to 6 ms; what remains is finding line ends, splitting and hashing, the irreducible work of reading 4.5 MB of text. Going further means a different design: parse while reading instead of after, process files in parallel, or keep running totals so the summary never rescans the log. That is usually where the next factor of ten is, not in another micro-optimisation.

## What the community settled on, and where it still argues

Settled: measure in release mode; criterion (or divan) for micro-benchmarks, with `black_box`; a sampling profiler with line tables and frame pointers before any change; allocations as the first suspect; iterators and slices before `unsafe`. The Performance Book is the shared reference.

Argued:

**Release profile defaults.** Some teams put `lto = "fat"` and `codegen-units = 1` everywhere; others keep the defaults and add them only after measuring a gain. This course sides with measuring: the build-time cost above is certain, the speed-up is not.

**Frame pointers by default.** Frame pointers cost a register and a little speed but make every profile, crash report and production `perf` session usable. Several Linux distributions now build with them by default; Rust does not, and many teams add `-C force-frame-pointers=yes` to their release builds.

**Faster hashers by default.** rust-analyzer bans the standard `HashMap` through `clippy.toml`; others say the default should stay DoS-resistant and switching should follow a profile. This course: switch where a profile shows hashing and the keys are trusted, behind a type alias so the choice is visible.

## When to break the rule

- **Optimise without a profile** when the cost is structural and visible in review: a `format!` or `to_string()` per item in a loop over millions, a `clone()` of a large value per request.
- **`get_unchecked`** in a measured hot loop where no assertion lets the optimiser prove the bound, with a `// SAFETY:` comment and a test that exercises the bounds.
- **`#[inline(always)]`** on a tiny function the profile shows is not being inlined in a hot path, measured before and after.
- **Fat LTO and one codegen unit** for a CPU-bound binary shipped to many machines, where a few percent is worth minutes of CI.

## How it fails in production

**Symptom: an endpoint is fast in development and slow in production, or the reverse.** Diagnosis: the two were not the same build. Development used `cargo run` (debug, 5 to 30 times slower here), or production was built with a different profile or without the target CPU features. Fix: benchmark and profile only release builds, and build production with the same profile you measured.

**Symptom: a service's latency grows with load, and CPU profiles show `malloc` and `free` near the top.** Diagnosis: per-request or per-item allocation (`to_string`, `format!`, `collect` into a temporary `Vec`) multiplied by traffic; the system allocator also contends across threads. Fix: borrow instead of owning in the hot path, reuse buffers, and, if allocation remains heavy, try jemalloc or mimalloc as the global allocator (the Performance Book's "Alternative Allocators" section), measured.

**Symptom: a benchmark in CI reports a 20% regression on a pull request that changed only documentation.** Diagnosis: noise on shared runners, exactly as the two criterion runs above showed. Fix: compare base and branch in the same job on the same machine, repeat, set a noise threshold, or count instructions; never block a merge on a single timed run.

**Symptom: a hash-map-heavy service slows to a crawl under a specific traffic pattern after someone switched to a fast hasher.** Diagnosis: keys from untrusted input with a non-DoS-resistant hash; crafted keys collide. Fix: SipHash (the default) for attacker-controlled keys; fast hashers only for keys you generate.

## What a reviewer flags

- **A speed claim without a benchmark, or a benchmark of a debug build.**
- **`Instant::now()` around an expression whose result is unused.** Use `black_box`, or criterion.
- **`to_string()`, `format!` or `collect::<Vec<_>>()` inside a per-item loop**, where a borrow or a reused buffer would do.
- **`get_unchecked` without a measurement and a `// SAFETY:` comment.** Try an `assert!`, a reslice or an iterator first.
- **`#[inline(always)]` without a profile.**
- **A faster hasher on keys that come from requests.**
- **`lto = "fat"` in a profile developers iterate with.**

## Exercises

The sandbox cannot run a profiler or a benchmark, and its timings would mean nothing. What it can do is count: the test file installs a counting allocator, which applies to the whole test binary, and each test runs alone in its own process, so the count is exact and the same every run.

```exercise
id: no-allocation-per-line
title: "Fix it: the hot loop allocates for every line"
prompt: |
  `requests_per_endpoint` is the dashboard's hottest function, and a profile shows the allocator at
  the top. It allocates a `String` per field, a `Vec` per line and a formatted key per line: about
  six allocations for every line of the log. The test file counts allocations with a counting
  global allocator, and `the_hot_loop_does_not_allocate_per_line` fails.

  Make the loop allocation-free: borrow the method and path from the log, key the map by them, and
  build owned `String`s only for the rows you return. Allocations that depend on the number of
  distinct endpoints (the map, the result, its strings) are fine. No `format!`: keep the method and
  path as separate keys instead of gluing them together and splitting them apart again. Done when
  the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    /// Counts requests per method and path in an access log whose lines are
    /// `METHOD PATH STATUS`, skipping lines that do not have exactly three fields.
    /// The busiest endpoint comes first; ties are ordered by method, then path.
    pub fn requests_per_endpoint(log: &str) -> Vec<(String, String, u64)> {
        let mut counts: HashMap<String, u64> = HashMap::new();
        for line in log.lines() {
            let fields: Vec<String> = line.split(' ').map(|f| f.to_string()).collect();
            if fields.len() != 3 {
                continue;
            }
            let key = format!("{} {}", fields[0], fields[1]);
            *counts.entry(key).or_insert(0) += 1;
        }
        let mut out: Vec<(String, String, u64)> = counts
            .into_iter()
            .map(|(key, n)| {
                let (method, path) = key.split_once(' ').unwrap_or((&key, ""));
                (method.to_string(), path.to_string(), n)
            })
            .collect();
        out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| (&a.0, &a.1).cmp(&(&b.0, &b.1))));
        out
    }
test_file:
  rust: |
    use exercise::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    // A counting allocator for this test binary: every allocation and
    // reallocation on this thread adds one.
    struct Counting;

    thread_local! {
        static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    }

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }

    #[global_allocator]
    static GLOBAL: Counting = Counting;

    fn allocations_during<T>(f: impl FnOnce() -> T) -> (T, usize) {
        let before = ALLOCATIONS.with(Cell::get);
        let result = f();
        (result, ALLOCATIONS.with(Cell::get) - before)
    }

    fn row(method: &str, path: &str, n: u64) -> (String, String, u64) {
        (method.to_string(), path.to_string(), n)
    }

    #[test]
    fn counts_each_endpoint_busiest_first() {
        let log = "GET /a 200\nGET /b 200\nPOST /a 201\nGET /a 404\nGET /b 500\nGET /a 200\n";
        let want = vec![
            row("GET", "/a", 3),
            row("GET", "/b", 2),
            row("POST", "/a", 1),
        ];
        assert_eq!(requests_per_endpoint(log), want);
    }

    #[test]
    fn ties_are_ordered_by_method_then_path() {
        let log = "POST /a 201\nGET /b 200\nGET /a 200\n";
        let want = vec![
            row("GET", "/a", 1),
            row("GET", "/b", 1),
            row("POST", "/a", 1),
        ];
        assert_eq!(requests_per_endpoint(log), want);
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let log = "GET /a 200\n\nGET /a\nGET /a 200 extra\nGET /a 200\n";
        assert_eq!(requests_per_endpoint(log), vec![row("GET", "/a", 2)]);
    }

    #[test]
    fn an_empty_log_has_no_endpoints() {
        assert_eq!(requests_per_endpoint(""), Vec::new());
    }

    #[test]
    fn the_hot_loop_does_not_allocate_per_line() {
        let paths = [
            "/api/lessons",
            "/api/progress",
            "/api/me",
            "/healthz",
            "/api/review",
        ];
        let mut log = String::new();
        for i in 0..2_000 {
            log.push_str(if i % 7 == 0 { "POST " } else { "GET " });
            log.push_str(paths[i % paths.len()]);
            log.push_str(" 200\n");
        }
        let (rows, allocations) = allocations_during(|| requests_per_endpoint(&log));
        assert_eq!(
            rows.len(),
            10,
            "expected 10 distinct endpoints, got {rows:?}"
        );
        assert!(
            allocations <= 40,
            "expected at most 40 allocations for 2,000 lines over 10 endpoints \
             (the map, the result, two strings per endpoint), got {allocations}"
        );
    }
forbid:
  - pattern: '\bformat!'
    message: "No `format!`: key the map by the borrowed method and path, and keep them separate."
hints:
  - "A `HashMap<(&str, &str), u64>` can borrow its keys from `log`, because the map does not outlive the function's input."
  - "`line.split(' ')` is already an iterator of `&str`. Take its first three items with `next()`, and check that a fourth `next()` is `None`; `let (Some(method), Some(path), Some(_), None) = (…) else { continue };` does both."
  - "Convert to owned strings once per endpoint, when you turn the map into the result: `method.to_owned()`."
time_limit_ms: 3000
```

## Try it locally

**A criterion benchmark.** In a library crate, add criterion as a dev-dependency and declare the benchmark without the built-in harness:

```toml
[dev-dependencies]
criterion = "0.8"

[[bench]]
name = "endpoints"
harness = false
```

Then `benches/endpoints.rs` (here with the function inlined, so the file stands alone; in your crate, call your library instead):

```rust
use criterion::{Criterion, criterion_group, criterion_main};
use std::collections::HashMap;
use std::hint::black_box;

fn requests_per_path(log: &str) -> Vec<(&str, u64)> {
    let mut counts: HashMap<&str, u64> = HashMap::new();
    for line in log.lines() {
        if let Some(path) = line.split(' ').nth(1) {
            *counts.entry(path).or_insert(0) += 1;
        }
    }
    let mut out: Vec<(&str, u64)> = counts.into_iter().collect();
    out.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    out
}

fn bench(c: &mut Criterion) {
    let log = "GET /api/lessons 200\nPOST /api/progress 201\n".repeat(20_000);
    c.bench_function("requests_per_path", |b| {
        b.iter(|| requests_per_path(black_box(&log)))
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
```

```bash
cargo bench                       # first run: a time line with three numbers per benchmark
cargo bench                       # second run: adds a change line against the saved baseline
taskset -c 2 cargo bench          # Linux: pin to one core and compare the spread
```

Expect output shaped like the runs above (`time: [low estimate high]`, then `change: […] (p = …)` and a verdict); HTML reports land in `target/criterion/`. Run it twice without changes to see your machine's noise before trusting any comparison.

**A flame graph.** Add a profiling profile to `Cargo.toml` and build with frame pointers:

```toml
[profile.profiling]
inherits = "release"
debug = "line-tables-only"
```

```bash
cargo install flamegraph          # provides `cargo flamegraph`; needs Linux perf (or DTrace on macOS)
RUSTFLAGS="-C force-frame-pointers=yes" cargo flamegraph --profile profiling --bin <your-binary>
# or, with samply (Linux, macOS, Windows), which opens the Firefox Profiler:
cargo install samply
samply record ./target/profiling/<your-binary>
```

On Linux both need `kernel.perf_event_paranoid` at 1 or lower (`sudo sysctl kernel.perf_event_paranoid=1`); without root, as on this lesson's machine, `perf record -e cpu-clock:u --user-callchains -g` still works and `perf script | inferno-collapse-perf | inferno-flamegraph > flame.svg` draws the graph (`cargo install inferno`). Open `flame.svg` in a browser, find the widest plateaus, and click to zoom into them.

**Bounds checks in the assembly.** `cargo install cargo-show-asm`, then `cargo asm --release <crate>::<function>`, and look for calls to `panic_bounds_check` inside the loop.

## Senior signals

- You refuse to discuss a speed-up without a release-mode benchmark, and you know a debug build can be 5 to 30 times slower for reasons that have nothing to do with your code.
- You know `black_box`, criterion's confidence intervals, and how much noise your own machine has before you read a percentage.
- You profile before changing anything, with line tables and frame pointers, and you can read a flame graph from its wide plateaus down to your own frame.
- You treat per-item allocation as the first suspect, count it with a twenty-line allocator, and remove it by borrowing from the input.
- You can price release profile settings in build time, and you know LTO helps only when hot paths cross crates.
- You remove bounds checks with asserts, reslicing, fixed-size types and iterators, and read the assembly to confirm; `get_unchecked` is a last resort with a safety comment.
- You know when to swap the hasher (trusted keys, a profile showing hashing) and when not to (HashDoS), and when to stop micro-optimising and change the design.

## Check yourself

```quiz
- q: |-
    Built with `cargo build --release`, what does this print for the first loop?

    ```rust
    use std::time::Instant;

    fn checksum(data: &[u8]) -> u64 {
        data.iter().fold(0u64, |h, &b| h.wrapping_mul(31).wrapping_add(u64::from(b)))
    }

    fn main() {
        let data = vec![7u8; 1_000_000];
        let start = Instant::now();
        for _ in 0..100 {
            checksum(&data);
        }
        println!("{:?} per call", start.elapsed() / 100);
    }
    ```
  options: ["About 5 µs, because only the first call does any real work", "About 0 ns, because the optimiser removes the unused calls", "About half a millisecond per call, the real cost of the fold", "It does not compile, because the result of checksum is unused"]
  answer: 1
  explanation: >-
    checksum has no side effects and its result is discarded, so the release build deletes the loop and the timer measures nothing; measured here, 0ns per call, against about 550 µs with black_box around the input and the result. Nothing is cached between calls, and an unused return value is not an error (only must_use types warn).
- q: >-
    A profile of a log-parsing function shows malloc, free and realloc in a third of the samples. Which change should come first?
  options: ["Borrow fields and keys from the input instead of allocating per line", "Replace the HashMap's SipHash with FxHash to cut per-line overhead", "Raise opt-level and enable fat LTO so allocations are optimised away", "Switch the global allocator to jemalloc, which allocates faster"]
  answer: 0
  explanation: >-
    The cheapest allocation is the one you do not make: in the worked example, borrowing fields and keys took 11 allocator calls per line to none and the time from about 17 ms to 7 ms. A faster allocator makes each call cheaper but keeps all of them; LTO does not remove allocations the program asks for; and hashing was 4% of that profile, not a third.
- q: >-
    Your criterion benchmark reports "Performance has regressed" by 19% (p = 0.00) after a change that only edited a comment. What is the most likely explanation?
  options: ["The p-value proves a real change, so the comment must have altered code", "Machine noise between the two runs; the statistics cannot see it", "The comment changed how rustc inlined the function, a real regression", "Criterion compares against a baseline saved from an earlier debug build"]
  answer: 1
  explanation: >-
    The test compares two sets of samples; if the machine was busier during one run, the samples differ significantly even though the code did not. Measured here, identical code reported a 19% regression and then a 20% improvement. Comments do not reach the optimiser, and cargo bench builds with the bench profile, which inherits release. Pin to a core, repeat, and compare within one run before believing a percentage.
- q: |-
    Which version of this loop still checks the index against the slice's length on every element, in a release build?

    ```rust
    pub fn a(data: &[u8], counts: &mut [u64]) {
        for &b in data { counts[usize::from(b)] += 1; }
    }
    pub fn b(data: &[u8], counts: &mut [u64]) {
        assert!(counts.len() >= 256);
        for &b in data { counts[usize::from(b)] += 1; }
    }
    pub fn c(data: &[u8], counts: &mut [u64; 256]) {
        for &b in data { counts[usize::from(b)] += 1; }
    }
    ```
  options: ["Only `a`, since nothing tells the compiler the slice holds 256 counters", "None, since LLVM hoists every bounds check out of a simple loop", "All three, since every index depends on the data being read", "`a` and `b`, since an assert is checked at run time and proves nothing"]
  answer: 0
  explanation: >-
    The index is a u8, so it is below 256; in b the assert proves the slice is at least that long, and in c the array type does. Only a must compare every byte with an unknown length. In the assembly, a's loop has the per-element check, b checks once at the assert, c has none; over 10 million bytes, a took 2.0 ms and the other two 1.6 ms. Hoisting works when the bound is known before the loop, which is what the assert supplies.
- q: >-
    A team adds lto = "fat" and codegen-units = 1 to its release profile, and the hot code of its service is in one crate. What should it expect?
  options: ["Faster incremental builds, since one codegen unit is less work to plan", "A smaller binary and no change to build time, since LTO runs at link time", "Slower builds, and a speed-up no larger than benchmark noise", "A large speed-up, since LTO optimises every function more aggressively"]
  answer: 2
  explanation: >-
    Cross-crate LTO helps when hot paths cross crate boundaries; when the hot code is in one crate the optimiser already sees it. Measured here, the log summary ran in 5.8 ms with fat LTO against 6.0-6.4 ms without, while a small server's rebuild after a one-line change went from about 1.4 s to about 9 s. The binary does shrink, but link-time work is build time.
```
