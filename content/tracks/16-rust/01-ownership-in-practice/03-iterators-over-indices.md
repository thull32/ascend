---
slug: iterators-over-indices
title: "Iterators over indices: chains, laziness, collect and what index loops cost"
description: Replace range(len(xs)) loops with the iterator vocabulary Rust code is written in, know what iter, iter_mut and into_iter yield, use laziness and collect deliberately, choose a for loop when it reads better, and see measured where index loops cost and where the optimiser erases the difference.
minutes: 45
difficulty: medium
tags: [rust, iterators, collect, clippy, performance, bounds-checks, languages]
---
Here is a fragment of a latency report, written the way a lot of production Python is:

```python
def spikes(samples, threshold):
    result = []
    for i in range(1, len(samples)):
        if samples[i] - samples[i - 1] > threshold:
            result.append(i)
    return result


def moving_average(samples, k):
    out = []
    for i in range(len(samples) - k + 1):
        out.append(sum(samples[i:i + k]) / k)
    return out


def slowest_endpoint(endpoints, latencies):
    best = None
    for i in range(len(endpoints)):
        if best is None or latencies[i] > latencies[best]:
            best = i
    return endpoints[best] if best is not None else None
```

And here is its first Rust port, index for index:

```rust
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
```

It agrees with the Python on the first three lines, and then the fourth call, a window wider than the data, does this in a debug build:

```text
[3]
[13.0, 40.666666666666664, 41.0, 42.0]
Some("/search")

thread 'main' (1213666) panicked at examples/report_port.rs:13:17:
attempt to subtract with overflow
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

In Python, `range(len(samples) - k + 1)` with a negative argument is simply empty, and the function returns `[]`. In Rust, `samples.len() - k + 1` is `usize` arithmetic: debug builds panic on the underflow, and release builds wrap it to a number near 2⁶⁴ and run until the inner index leaves the slice (`index out of bounds: the len is 6 but the index is 6`). The index loop carried a Python assumption, that out-of-range arithmetic is harmless, into a language where it is not.

The reviewer's comments go beyond the bug:

1. **Every loop rebuilds by hand a shape the standard library names.** Consecutive pairs are `windows(2)`, a sliding window is `windows(k)`, "the largest by some key" is `max_by_key`. The reader has to reverse-engineer each loop to find out which it is.
2. **Each index is a claim the compiler checks at run time.** `samples[i - 1]` is safe because the range starts at 1; `latencies[i]` is safe only if the two vectors have the same length, which nothing checks. Move a line and the claim breaks.
3. **`&Vec<u32>`** wants `&[u32]` ([borrowing in signatures](/learn/rust/ownership-in-practice/borrowing-in-signatures) covers why).

Clippy's default lints agree with part of this: `ptr_arg` four times, and `needless_range_loop` once, on the inner `j` loop. They say nothing about the outer loops, because there `i` is used for more than indexing one collection. The lint finds the easy cases; the review finds the rest.

## The rewrite, and three ways to iterate

```rust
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
```

`windows(k)` yields every run of `k` consecutive elements as a borrowed slice, and yields nothing when `k` is larger than the slice, so the underflow has nowhere to happen (it panics on `k == 0`, a documented precondition, hence the guard). The `saturating_sub` also removes a second latent bug: the port's `samples[i - 1] + threshold` can overflow. Two details are judgement rather than vocabulary. `max_by_key` returns the *last* of several equal maxima, while the Python loop keeps the first, so the chain reverses before it looks. And `zip` stops at the shorter input: if the two slices differ in length, the index version panics and the `zip` version quietly ignores the extra items. When unequal lengths are a bug, assert it, or better, change the data model to one slice of `(endpoint, ms)` pairs so the mismatch cannot be represented.

There are three ways to iterate a collection, and they differ in what they yield, which is to say in ownership:

| Call | `for` sugar | Yields | Afterwards |
|---|---|---|---|
| `v.iter()` | `for x in &v` | `&T` | `v` is unchanged and usable |
| `v.iter_mut()` | `for x in &mut v` | `&mut T` | `v` is usable; its elements may have changed |
| `v.into_iter()` | `for x in v` | `T`, by value | `v` is gone: its elements were moved out |

The sugar is literal. The Rust Reference ("Iterator loops") defines `for pattern in expr` as a loop over `IntoIterator::into_iter(expr)`, and the standard library implements `IntoIterator` for `&Vec<T>` (yielding `&T`), for `&mut Vec<T>` (yielding `&mut T`) and for `Vec<T>` (yielding `T`). The Rust API Guidelines' C-ITER names the convention: a collection's iterator methods are `iter`, `iter_mut` and `into_iter`. Forgetting the `&` is the most common way to meet the third row:

```rust fails
fn main() {
    let mut names = vec![String::from("ana"), String::from("bo")];

    for name in &names {
        let _: &String = name; // `&names` is `names.iter()`: shared references
    }
    for name in &mut names {
        name.make_ascii_uppercase(); // `&mut names` is `names.iter_mut()`
    }
    for name in names {
        let owned: String = name; // `names` is `names.into_iter()`: the Strings themselves
        println!("{owned}");
    }
    println!("{}", names.len());
}
```

```text
error[E0382]: borrow of moved value: `names`
  --> examples/three_ways.rs:14:20
   |
 2 |     let mut names = vec![String::from("ana"), String::from("bo")];
   |         --------- move occurs because `names` has type `Vec<String>`, which does not implement the `Copy` trait
...
10 |     for name in names {
   |                 ----- `names` moved due to this implicit call to `.into_iter()`
...
14 |     println!("{}", names.len());
   |                    ^^^^^ value borrowed here after move
```

Consuming iteration is not a mistake to avoid; it is the tool for taking things out of a collection without copying them. `for name in names` moves each `String` out, which is exactly what you want when the vector's job is done.

## The vocabulary, from comprehensions

Python's comprehensions, generator expressions and `itertools` map onto iterator adapters almost one for one:

| Python | Rust |
|---|---|
| `[f(x) for x in xs]` | `xs.iter().map(f).collect()` |
| `[x for x in xs if p(x)]` | `xs.iter().filter(p).collect()` |
| `[y for x in xs if (y := f(x)) is not None]` | `xs.iter().filter_map(f)` |
| `[y for x in xs for y in f(x)]` | `xs.iter().flat_map(f)` |
| `enumerate(xs)`, `zip(xs, ys)` | `.enumerate()`, `.zip(ys)` |
| `zip(xs, xs[1:])`, `xs[i:i+k]` for each `i` | `.windows(2)`, `.windows(k)` (slices only) |
| `xs[i:i+k]` for `i` in steps of `k` | `.chunks(k)` (slices only) |
| `itertools.takewhile`, `itertools.islice(xs, 1, None)`, `reversed` | `.take_while(p)`, `.skip(1)`, `.rev()` |
| `sum`, `any`, `all` | `.sum()`, `.any(p)`, `.all(p)` |
| `next((x for x in xs if p(x)), None)` | `.find(p)` |
| `next((i for i, x in enumerate(xs) if p(x)), None)` | `.position(p)` |
| `min(xs, key=f)` | `.min_by_key(f)` (an `Option`: empty input is `None`, not a `ValueError`) |
| `functools.reduce` | `.fold(init, f)` |
| `itertools.chain(xs, ys)` | `.chain(ys)` |
| peeking at the next item | `.peekable()`, then `.peek()` or `.next_if(p)` |

Here they are on a small request log, each with the Python it replaces:

```rust
struct Hit<'a> {
    method: &'a str,
    path: &'a str,
    status: u16,
    ms: u32,
}

fn parse(line: &str) -> Option<Hit<'_>> {
    let mut fields = line.split_whitespace();
    Some(Hit {
        method: fields.next()?,
        path: fields.next()?,
        status: fields.next()?.parse().ok()?,
        ms: fields.next()?.parse().ok()?,
    })
}

fn main() {
    let log = "GET /login 200 41\nGET /search 200 210\nGET /search 200 180\n\
               POST /cart 500 95\ngarbage\nGET /health 200 2\nPOST /cart 201 88";

    // [parse(l) for l in log.splitlines() if parse(l)]: filter_map drops the Nones
    let hits: Vec<Hit> = log.lines().filter_map(parse).collect();

    // sum(h.ms for h in hits)
    let total: u32 = hits.iter().map(|h| h.ms).sum();
    // any(h.status >= 500 for h in hits)
    let any_errors = hits.iter().any(|h| h.status >= 500);
    // next(i for i, h in enumerate(hits) if h.method == "POST")
    let first_post = hits.iter().position(|h| h.method == "POST");
    // min(hits, key=lambda h: h.ms)
    let fastest = hits.iter().min_by_key(|h| h.ms).map(|h| h.path);
    println!("{total} ms, errors: {any_errors}, first POST at {first_post:?}, fastest {fastest:?}");

    // [b.ms - a.ms for a, b in zip(hits, hits[1:])]
    let deltas: Vec<i64> = hits
        .windows(2)
        .map(|w| i64::from(w[1].ms) - i64::from(w[0].ms))
        .collect();
    // [sum(h.ms for h in hits[i:i+2]) for i in range(0, len(hits), 2)]
    let pairs: Vec<u32> = hits
        .chunks(2)
        .map(|c| c.iter().map(|h| h.ms).sum())
        .collect();
    println!("deltas {deltas:?}, per pair {pairs:?}");

    // itertools.takewhile / islice
    let warm_up: Vec<u32> = hits
        .iter()
        .map(|h| h.ms)
        .take_while(|&ms| ms < 200)
        .collect();
    let after_first: Vec<&str> = hits.iter().skip(1).rev().map(|h| h.path).collect();
    println!("warm-up {warm_up:?}, rest reversed {after_first:?}");

    // [c for h in hits for c in h.path.split("/") if c]
    let segments: Vec<&str> = hits
        .iter()
        .flat_map(|h| h.path.split('/'))
        .filter(|s| !s.is_empty())
        .chain(["end"])
        .collect();
    println!("{segments:?}");

    // collapse runs of the same path: peek at the next item before taking it
    let mut runs = Vec::new();
    let mut iter = hits.iter().peekable();
    while let Some(hit) = iter.next() {
        let mut count = 1;
        while iter.next_if(|next| next.path == hit.path).is_some() {
            count += 1;
        }
        runs.push((hit.path, count));
    }
    println!("{runs:?}");

    // functools.reduce: errors and their total time, in one pass
    let (errors, error_ms) = hits
        .iter()
        .filter(|h| h.status >= 500)
        .fold((0, 0), |(n, ms), h| (n + 1, ms + h.ms));
    let all_fast = hits.iter().all(|h| h.ms < 300);
    let cart = hits.iter().find(|h| h.path == "/cart").map(|h| h.status);
    println!(
        "{errors} errors ({error_ms} ms), all under 300: {all_fast}, first /cart status {cart:?}"
    );
}
```

```text
616 ms, errors: true, first POST at Some(3), fastest Some("/health")
deltas [169, -30, -85, -93, 86], per pair [251, 275, 90]
warm-up [41], rest reversed ["/cart", "/health", "/cart", "/search", "/search"]
["login", "search", "search", "cart", "health", "cart", "end"]
[("/login", 1), ("/search", 2), ("/cart", 1), ("/health", 1), ("/cart", 1)]
1 errors (95 ms), all under 300: true, first /cart status Some(500)
```

Notice what the closures receive. `hits.iter()` yields `&Hit`, so `filter`'s closure gets a `&&Hit` and `find`'s gets one too, while `map`'s gets `&Hit`. Patterns like `|&ms|` and `|&(_, ms)|` destructure those references. The `peekable` loop is a `while let` because it consumes a variable number of items per step, which no single adapter expresses.

## Laziness: nothing runs until something consumes

An adapter such as `map` or `filter` does no work. It returns a new iterator that wraps the old one and remembers the closure. Work happens when a **consumer** (`collect`, `sum`, `count`, `find`, `for_each`, a `for` loop) calls `next()`, and then each element travels through the whole chain before the next one starts:

```rust
fn main() {
    let ms = [41, 210, 180, 95];
    let first_slow = ms
        .iter()
        .map(|m| {
            println!("  map    {m}");
            m * 2
        })
        .filter(|m| {
            println!("  filter {m}");
            *m > 300
        })
        .next();
    println!("{first_slow:?}");
}
```

```text
  map    41
  filter 82
  map    210
  filter 420
Some(420)
```

Trace it: `next()` asks `filter` for an item; `filter` asks `map`; `map` takes 41 from the slice and returns 82; `filter` rejects 82 and asks `map` again; `map` returns 420; `filter` accepts it and `next()` returns. Elements 180 and 95 are never touched. A Python list comprehension would have built the whole doubled list first; this behaves like a chain of generator expressions, except that the compiler turns it into one loop.

The flip side is that a chain without a consumer does nothing at all, and rustc says so:

```rust
fn main() {
    let mut sent = Vec::new();
    let ids = vec![3, 1, 2];
    ids.iter().map(|id| sent.push(*id));
    println!("sent {} notifications", sent.len());
}
```

```text
warning: unused `Map` that must be used
 --> examples/lazy_warn.rs:4:5
  |
4 |     ids.iter().map(|id| sent.push(*id));
  |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
  |
  = note: iterators are lazy and do nothing unless consumed
  = note: `#[warn(unused_must_use)]` (part of `#[warn(unused)]`) on by default
help: use `let _ = ...` to ignore the resulting value
  |
4 |     let _ = ids.iter().map(|id| sent.push(*id));
  |     +++++++
```

(A second warning, `map_unit_fn`, follows and suggests `for_each`.) The program prints `sent 0 notifications`. Note the first suggestion, `let _ = ...`: it silences the warning and keeps the bug. A side effect belongs in a `for` loop.

## `collect`: one consumer, many results

`collect` builds whatever implements `FromIterator` for the item type, and the type you ask for decides what it does:

```rust
use std::collections::{BTreeMap, HashSet};

fn main() {
    let raw = "eu-west-1=41, us-east-1=210, eu-west-1=95";
    let pairs = raw.split(", ").filter_map(|p| p.split_once('='));

    let regions: HashSet<&str> = pairs.clone().map(|(r, _)| r).collect();
    let last_by_region: BTreeMap<&str, &str> = pairs.clone().collect();
    let letters: String = raw.chars().filter(|c| c.is_ascii_alphabetic()).collect();
    let parsed: Result<Vec<u32>, _> = pairs.clone().map(|(_, ms)| ms.parse::<u32>()).collect();
    let bad = ["41", "2x0", "95"]
        .iter()
        .map(|s| s.parse::<u32>())
        .collect::<Result<Vec<_>, _>>();

    println!("{} regions; {last_by_region:?}", regions.len());
    println!("{letters}");
    println!("{parsed:?} / {bad:?}");
}
```

```text
2 regions; {"eu-west-1": "95", "us-east-1": "210"}
euwestuseasteuwest
Ok([41, 210, 95]) / Err(ParseIntError { kind: InvalidDigit })
```

A map collected from pairs keeps the last value for a repeated key, like `dict(pairs)`. Collecting `Result`s into `Result<Vec<_>, _>` stops at the first `Err` and returns it, which is how you use `?`-like short-circuiting inside a chain. (`pairs.clone()` copies the iterator's position, not the data: it is a few words.)

Because the target type decides, `collect` needs to know it, either from an annotation on the binding (`let regions: HashSet<&str>`) or from the turbofish (`collect::<Result<Vec<_>, _>>()`, where `_` lets inference fill the parts it can). Without either, the compiler cannot choose:

```rust fails
fn main() {
    let ms = ["41", "210", "95"].iter().map(|s| s.parse::<u32>()).collect();
    println!("{ms:?}");
}
```

```text
error[E0283]: type annotations needed
 --> examples/collect_infer.rs:2:9
  |
2 |     let ms = ["41", "210", "95"].iter().map(|s| s.parse::<u32>()).collect();
  |         ^^                                                        ------- type must be known at this point
  |
  = note: the type must implement `FromIterator<Result<u32, ParseIntError>>`
```

There are at least two reasonable answers here, `Vec<Result<u32, _>>` and `Result<Vec<u32>, _>`, which is exactly why the choice is yours to write. Inference usually needs help only when nothing downstream constrains the result; in a function whose return type is `Result<Vec<u32>, E>`, a bare `.collect()` in tail position is enough.

## What index loops cost

Clippy's `needless_range_loop` (style, warns by default) flags `for i in 0..v.len()` when `i` is only used to index `v`. Its documentation gives two reasons: iterating the collection states the intent more clearly, and it is "probably faster" because it eliminates the bounds check that indexing does. The first reason always holds. The second needs measuring, and so does the Rust Programming Language's claim in chapter 13 ("Performance in Loops vs. Iterators") that iterators are a zero-cost abstraction that compiles to roughly the code you would write by hand.

Each loop below ran over 100,000 random `u32` values (`f32` for the matrix), compiled with `rustc 1.98.1` in release mode on a 32-thread Ryzen 9 9950X3D under WSL2, best of 15 rounds, five or six runs on a shared machine under heavy load (load average about 30); the ranges are the spread between runs:

| Loop | Index loop | Iterator | Hand-written `for x in &v` |
|---|---|---|---|
| Sum | 0.11–0.18 ns/element | `iter().sum()`: 0.11–0.19 | |
| Dot product of two slices | 0.19–0.23 | `zip`: 0.19–0.22 | |
| `out[i] = a[i] + b[i]` | 0.08–0.10 | `zip` of three: 0.08–0.10 | |
| Sum of squares of the even values | 0.18–0.25 | `filter`, `map`, `sum`: 0.22–0.25 | 0.18–0.25 |
| Count of spikes (`v[i]` against `v[i - 1]`) | 0.27–0.38 | `windows(2)`: 0.34–0.43 | |
| 200×200 matrix multiply over `Vec<Vec<f32>>` | 0.65–0.75 ns per multiply-add | rows zipped as slices: 0.087–0.10 | |

On the first five rows, nothing separates the three styles beyond this machine's noise. The zero-cost claim holds for the chains, and the bounds-check cost of the index loops is zero too. The assembly says why. In the sum, the loop bound is `v.len()`, so LLVM proves every `v[i]` is in range and emits no check at all. In the dot product and the output loop, the second slice's length is unknown, so the function keeps a call to `panic_bounds_check`, but LLVM compares the lengths once before the loop and runs a vectorised loop (packed `paddq`, `pmuludq` instructions processing several elements per step) whenever the check cannot fail. A bounds check that is hoisted out of the loop costs one comparison per call, not one per element.

The last row is the honest exception, and it is a common shape: nested `Vec<Vec<T>>` indexed as `c[i][j] += a[i][k] * b[k][j]`.

```rust
#[inline(never)]
fn matmul_index(a: &[Vec<f32>], b: &[Vec<f32>], c: &mut [Vec<f32>]) {
    let n = a.len();
    for i in 0..n {
        for k in 0..n {
            for j in 0..n {
                c[i][j] += a[i][k] * b[k][j];
            }
        }
    }
}

#[inline(never)]
fn matmul_iter(a: &[Vec<f32>], b: &[Vec<f32>], c: &mut [Vec<f32>]) {
    for (c_row, a_row) in c.iter_mut().zip(a) {
        for (&a_ik, b_row) in a_row.iter().zip(b) {
            for (c_ij, &b_kj) in c_row.iter_mut().zip(b_row) {
                *c_ij += a_ik * b_kj;
            }
        }
    }
}
```

The index version compiled to a scalar inner loop (`mulss`, `addss`: one float at a time) with five bounds-check call sites, re-reading each row's pointer and length and checking `j` on every multiply-add. The iterator version takes each row once as a slice, the `zip` already accounts for both lengths, and LLVM vectorised it (`mulps`, `addps`: four floats per instruction). That is the 7× in the table. The general rule: the optimiser removes bounds checks it can prove, and hoists checks it can test once; it cannot do either when each access goes through a fresh lookup whose length it cannot pin down, and then the per-element check also blocks vectorisation.

So the case for iterators is mostly not speed. It is that `windows(k)` cannot underflow, `zip` cannot read past the shorter slice, and `enumerate` cannot drift from the element it numbers. Speed is the reason only in loops like the last row, which a profiler will show you.

## When a `for` loop reads better

The Rust Programming Language, in "Choosing Between Loops and Iterators" (chapter 13), says most Rust programmers prefer the iterator style, because the code states the high-level objective instead of the bookkeeping. That preference has limits that experienced reviewers respect, and clippy encodes one of them: `needless_for_each` (pedantic) flags `.for_each(|x| { ... })` that would be simpler as a plain `for` loop. A `for` loop is the better tool when:

- **the body has side effects**: logging, sending, pushing into two collections, writing to a map (`*totals.entry(k).or_insert(0) += ms` in a `for` loop is idiomatic);
- **the loop exits early with state** that a chain would have to thread through `try_fold` or a tuple accumulator;
- **the body uses `?`.** Inside a closure, `?` returns from the closure, not from the function:

```rust fails
use std::num::ParseIntError;

pub fn total_ms(lines: &[&str]) -> Result<u32, ParseIntError> {
    let total = lines.iter().map(|line| line.parse::<u32>()?).sum();
    Ok(total)
}
```

```text
error[E0277]: the `?` operator can only be used in a closure that returns `Result` or `Option` (or another type that implements `FromResidual`)
 --> examples/try_closure.rs:4:60
  |
4 |     let total = lines.iter().map(|line| line.parse::<u32>()?).sum();
  |                                  ------                    ^ cannot use the `?` operator in a closure that returns `u32`
  |                                  |
  |                                  this function should return `Result` or `Option` to accept `?`
```

For a one-step chain, the fix is to keep the `Result`s in the chain and let the consumer short-circuit (`Sum` and `FromIterator` are implemented for `Result`). When the loop also skips lines and stops at a marker, a `for` loop with `?` says it more plainly than any chain:

```rust
use std::num::ParseIntError;

/// `?` inside a chain: `Sum` is implemented for `Result`, so the error short-circuits.
pub fn total_ms(lines: &[&str]) -> Result<u32, ParseIntError> {
    lines.iter().map(|line| line.parse::<u32>()).sum()
}

/// Early exit, a skip counter and `?`: a `for` loop says it plainly.
pub fn read_batch(lines: &[&str]) -> Result<(Vec<u32>, usize), ParseIntError> {
    let mut values = Vec::new();
    let mut skipped = 0;
    for line in lines {
        let line = line.trim();
        if line == "END" {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            skipped += 1;
            continue;
        }
        values.push(line.parse()?);
    }
    Ok((values, skipped))
}

fn main() {
    println!("{:?}", total_ms(&["41", "210", "95"]));
    println!("{:?}", total_ms(&["41", "2x0"]));
    println!("{:?}", read_batch(&["41", "# warm-up", "", "95", "END", "oops"]));
}
```

```text
Ok(346)
Err(ParseIntError { kind: InvalidDigit })
Ok(([41, 95], 2))
```

The `for` loop still iterates rather than indexes: the choice is between a chain and a loop body, never between either and `0..len`. On long chains there is no written rule. This course's position: a chain should read as one sentence; when it needs a closure of more than a few lines, a `let` to name an intermediate result, or a comment to explain a `fold`'s accumulator, split it or write the loop.

## `itertools`, for what the standard library leaves out

`itertools` is the crate the ecosystem reaches for when `std` stops (it is also one of the exercise sandbox's allowed dependencies). Importing its `Itertools` trait adds methods to every iterator:

```rust
use itertools::Itertools;

fn main() {
    let ms = [41, 210, 180, 95, 2, 88];
    let paths = ["/search", "/search", "/cart", "/login", "/login", "/login"];

    // Pairs of neighbours as tuples, not slices.
    let rising = ms.iter().tuple_windows().filter(|(a, b)| b > a).count();
    // Runs of equal adjacent items, with their lengths.
    let runs: Vec<(usize, &str)> = paths.iter().copied().dedup_with_count().collect();
    // How often each item appears, and a joined list of the distinct ones.
    let counts = paths.iter().counts();
    let distinct = paths.iter().unique().join(", ");

    println!("{rising} rises; runs {runs:?}");
    println!("{} paths, /login x{}; {distinct}", counts.len(), counts[&"/login"]);
}
```

```text
2 rises; runs [(2, "/search"), (1, "/cart"), (3, "/login")]
3 paths, /login x3; /search, /cart, /login
```

`dedup_with_count` does in one call what the `peekable` loop above did by hand. Others worth knowing are `chunk_by` (group adjacent items by a key), `sorted_by_key`, `interleave`, `cartesian_product` and the `izip!` macro for zipping more than two iterators. Check the standard library first, though: it has absorbed several of these over the years, such as `slice::chunk_by` (Rust 1.77).

## Writing your own iterator

An iterator is any type with `type Item` and a `fn next(&mut self) -> Option<Self::Item>`; every adapter in this lesson is then available on it. A retry policy is a natural one:

```rust
use std::iter;
use std::time::Duration;

/// Retry delays: double each time, capped at `max`, for at most `attempts` retries.
pub struct Backoff {
    next: Duration,
    max: Duration,
    remaining: u32,
}

impl Backoff {
    pub fn new(base: Duration, max: Duration, attempts: u32) -> Self {
        Backoff {
            next: base,
            max,
            remaining: attempts,
        }
    }
}

impl Iterator for Backoff {
    type Item = Duration;

    fn next(&mut self) -> Option<Duration> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let delay = self.next;
        self.next = (self.next * 2).min(self.max);
        Some(delay)
    }
}

/// The same sequence from the standard library's building blocks.
pub fn backoff(base: Duration, max: Duration, attempts: usize) -> impl Iterator<Item = Duration> {
    iter::successors(Some(base), move |d| Some((*d * 2).min(max))).take(attempts)
}

fn main() {
    let base = Duration::from_millis(100);
    let max = Duration::from_secs(1);
    let a: Vec<u128> = Backoff::new(base, max, 6).map(|d| d.as_millis()).collect();
    let b: Vec<u128> = backoff(base, max, 6).map(|d| d.as_millis()).collect();
    let total: Duration = Backoff::new(base, max, 6).sum();
    println!("{a:?}\n{b:?}\ntotal {total:?}");
}
```

```text
[100, 200, 400, 800, 1000, 1000]
[100, 200, 400, 800, 1000, 1000]
total 3.5s
```

Write the struct when the iterator is part of your API, has a name worth documenting, or needs extra methods. Return `impl Iterator<Item = T>` built from `iter::successors`, `iter::from_fn` or adapters when the caller only needs to loop: the concrete type stays private, nothing is allocated, and the caller decides whether to `collect`, `take` or `sum`. The same return type is how a struct exposes a filtered view of its contents without building a `Vec` (the previous lesson showed `fn open(&self) -> impl Iterator<Item = &Task>`).

## Iterator invalidation: a compile error, not a `RuntimeError`

Changing a collection while iterating over it is a bug in every language. Python catches some of it at run time:

```python
sessions = {"a1": 100, "b2": 340, "c3": 90}
now = 120
for sid, expires_at in sessions.items():
    if expires_at <= now:
        del sessions[sid]
print(sessions)
```

```text
Traceback (most recent call last):
  (the file path is trimmed)
    for sid, expires_at in sessions.items():
                           ~~~~~~~~~~~~~~^^
RuntimeError: dictionary changed size during iteration
```

For lists it does not even do that: removing from a list inside `for x in xs` silently skips the element after each removal (`[1, 2, 2, 3]` with every `2` removed that way leaves `[1, 2, 3]`). The Rust version of the dictionary loop does not compile, because the loop holds a shared borrow of the map for its whole duration and `remove` needs an exclusive one:

```rust fails
use std::collections::HashMap;

fn main() {
    let mut sessions = HashMap::from([("a1", 100), ("b2", 340), ("c3", 90)]);
    let now = 120;
    for (id, expires_at) in &sessions {
        if *expires_at <= now {
            sessions.remove(id);
        }
    }
    println!("{sessions:?}");
}
```

```text
error[E0502]: cannot borrow `sessions` as mutable because it is also borrowed as immutable
 --> examples/evict.rs:8:13
  |
6 |     for (id, expires_at) in &sessions {
  |                             ---------
  |                             |
  |                             immutable borrow occurs here
  |                             immutable borrow later used here
7 |         if *expires_at <= now {
8 |             sessions.remove(id);
  |             ^^^^^^^^^^^^^^^^^^^ mutable borrow occurs here
```

The fix is a method that owns both the iteration and the removal:

```rust
use std::collections::HashMap;

fn main() {
    let mut sessions = HashMap::from([("a1", 100), ("b2", 340), ("c3", 90)]);
    let now = 120;
    sessions.retain(|_, expires_at| *expires_at > now);
    println!("{sessions:?}");
}
```

```text
{"b2": 340}
```

`retain` exists on `Vec`, `VecDeque`, `String`, `HashMap`, `HashSet` and the B-tree collections. When you also need the removed items, `extract_if` (stable on `Vec` since Rust 1.87 and on `HashMap` since 1.88) removes the matching entries and yields them by value, as the first exercise below shows.

## What the community settled on, and where it still argues

Settled: iterate, don't index. Clippy's `needless_range_loop` and `explicit_counter_loop` (a hand-maintained counter that should be `enumerate`, complexity, on by default) are both on in a plain `cargo clippy`, `manual_find` (complexity) flags a loop that reimplements `find`, and the Rust Programming Language says most Rust programmers prefer the iterator style. The API Guidelines' C-ITER fixes the names. The zero-cost claim is the Book's, and the measurements above support it for chains of adapters.

Argued: how far to push chains. Clippy's own `needless_for_each` points the other way for side-effecting bodies, and a `fold` with a three-field tuple accumulator is often a loop in disguise. The course's position is above: a chain is a sentence, a loop is a paragraph, and you pick by what the code does, not by which looks more functional.

## When to break the rule

- **The index is the data.** Algorithms that jump (binary search, two pointers moving towards each other, dynamic programming over `dp[i - 1][j]`) need positions. Keep the index, and keep the arithmetic checked (`checked_sub`, or a loop range that cannot underflow).
- **Mutating one element while reading another** in the same slice (`v[i] += v[i - 1]` for a prefix sum) fights the borrow checker in iterator form. An index loop, or `split_at_mut`, is clearer.
- **Parallel arrays that must stay in step.** `zip` silently truncates; if unequal lengths are a bug, assert the lengths first, or restructure into one slice of structs.
- **Hot loops where measurement shows a check survived.** Re-slice up front (`let b = &b[..a.len()];`), which turns many checks into one, or restructure into row slices as in the matrix example.

## How it fails in production

**Symptom: a worker panics with `attempt to subtract with overflow` in a debug or test build, or with `index out of bounds` in release, on an input smaller than usual.** Diagnosis: `len() - k` or `i - 1` in `usize` on an index loop translated from Python, where the same arithmetic produced an empty range. The release build wrapped the subtraction and ran off the end. Fix: `windows`, `chunks`, `skip` and `zip`, which encode the edge cases, or `checked_sub` where an index is genuinely needed.

**Symptom: a nightly report silently drops the last few rows after an upstream change.** Diagnosis: two parallel vectors zipped together have different lengths, and `zip` stopped at the shorter. The index loop it replaced would have panicked. Fix: one vector of records instead of parallel vectors; failing that, an explicit length check with an error.

**Symptom: a numeric hot path is several times slower than expected, and a profile shows it spending its time on the indexing lines.** Diagnosis: nested `Vec<Vec<T>>` indexed inside an inner loop, as in the matrix multiply: per-element bounds checks that also prevent vectorisation (0.65–0.75 ns against 0.09–0.10 ns per multiply-add here). Fix: iterate rows as slices, or store the matrix in one flat `Vec<T>` and take each row as a sub-slice.

## What a reviewer flags

- **`for i in 0..v.len()` that only reads `v[i]`.** `for x in &v`.
- **A counter incremented next to a `for` loop.** `enumerate`.
- **`i - 1`, `len() - k` in `usize` arithmetic.** `windows`, `skip`, `checked_sub`.
- **Parallel vectors indexed by one `i`.** `zip` plus a length check, or one vector of structs.
- **`.map(...)` for side effects, or an unconsumed chain.** A `for` loop.
- **`collect` into a `Vec` only to iterate it again, or to call `.len()`.** Keep the iterator; use `count()`.
- **Removing from a collection while looping over it, worked around with a cloned key list.** `retain` or `extract_if`.
- **A chain that needs a comment to be understood.** Name a step with `let`, or write the loop.

## Exercises

```exercise
id: evict-while-iterating
title: "Fix it: evict expired sessions without copying their ids"
prompt: |
  `evict_expired` does not compile: it removes entries from the map it is iterating over (E0502),
  the Rust form of Python's "dictionary changed size during iteration". It also copies every
  evicted id with `.clone()`.

  Restructure it so that the map gives up the expired entries itself and hands their ids back by
  value. No `.clone()`, `.cloned()`, `.to_string()` or `.to_owned()` may be left in the file.
  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    pub struct Session {
        pub user: String,
        pub expires_at: u64,
    }

    #[derive(Default)]
    pub struct Sessions {
        by_id: HashMap<String, Session>,
    }

    impl Sessions {
        pub fn insert(&mut self, id: String, user: String, expires_at: u64) {
            self.by_id.insert(id, Session { user, expires_at });
        }

        pub fn get(&self, id: &str) -> Option<&Session> {
            self.by_id.get(id)
        }

        pub fn len(&self) -> usize {
            self.by_id.len()
        }

        pub fn is_empty(&self) -> bool {
            self.by_id.is_empty()
        }

        /// Removes every session that has expired at `now` and returns the removed
        /// sessions' ids, sorted.
        pub fn evict_expired(&mut self, now: u64) -> Vec<String> {
            let mut evicted = Vec::new();
            for (id, session) in &self.by_id {
                if session.expires_at <= now {
                    self.by_id.remove(id);
                    evicted.push(id.clone());
                }
            }
            evicted.sort();
            evicted
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn sessions() -> Sessions {
        let mut s = Sessions::default();
        s.insert("c3".to_string(), "cy".to_string(), 90);
        s.insert("a1".to_string(), "ana".to_string(), 100);
        s.insert("b2".to_string(), "bo".to_string(), 340);
        s.insert("d4".to_string(), "dee".to_string(), 120);
        s
    }

    #[test]
    fn returns_the_expired_ids_sorted() {
        let mut s = sessions();
        assert_eq!(s.evict_expired(120), vec!["a1", "c3", "d4"]);
    }

    #[test]
    fn removes_the_expired_sessions() {
        let mut s = sessions();
        s.evict_expired(120);
        assert_eq!(s.len(), 1, "only b2 should be left");
        assert!(
            s.get("a1").is_none(),
            "a1 expired at 100 and should be gone"
        );
    }

    #[test]
    fn keeps_the_live_sessions_intact() {
        let mut s = sessions();
        s.evict_expired(120);
        let b2 = s
            .get("b2")
            .map(|session| (session.user.as_str(), session.expires_at));
        assert_eq!(b2, Some(("bo", 340)));
    }

    #[test]
    fn evicting_with_nothing_expired_changes_nothing() {
        let mut s = sessions();
        assert!(s.evict_expired(10).is_empty());
        assert_eq!(s.len(), 4);
    }

    #[test]
    fn evicting_everything_leaves_an_empty_store() {
        let mut s = sessions();
        assert_eq!(s.evict_expired(1_000).len(), 4);
        assert!(s.is_empty());
    }
forbid:
  - pattern: '\.(clone|cloned|to_string|to_owned)\(\)'
    message: "The ids are already owned by the map: take them out of it instead of copying them."
hints:
  - "`retain` would fix the borrow error, but its closure only sees `&String`, so you would have to copy each id. Look for a method that removes entries and gives them to you."
  - "`HashMap::extract_if` (Rust 1.88) takes a predicate, removes the entries it accepts and yields them as owned `(key, value)` pairs. Map each pair to its key and collect."
  - "Another way: `std::mem::take(&mut self.by_id)`, then `into_iter().partition(...)` into the expired and the live maps, and put the live one back."
time_limit_ms: 3000
```

```exercise
id: latency-report-without-indices
title: "Make it idiomatic: a latency report without index loops"
prompt: |
  This latency report is a line-by-line port of Python `range(len(...))` loops. Its tests pass.
  Rewrite it in the iterator vocabulary: consecutive pairs and sliding windows with `windows`,
  positions with `enumerate`, the first match with `find`, parsing with `collect` into a `Result`
  or a `for` loop over `lines().enumerate()`, whichever reads better to you.

  The reviewer's rules: no range loops (`for i in 0..` or any `for _ in start..`), no `while`
  loops, and no indexing with a computed position (`v[i]`, `v[i - 1]`); constant indices such as
  `pair[0]` on a window are fine. A plain `for request in requests` loop is fine where the body has
  a side effect. Done when the tests pass, clippy is quiet and none of those patterns is left.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    pub struct Request {
        pub endpoint: String,
        pub ms: u32,
    }

    /// Positions where latency rose by more than `threshold` ms over the previous sample.
    pub fn spikes(samples: &[u32], threshold: u32) -> Vec<usize> {
        let mut result = Vec::new();
        for i in 1..samples.len() {
            if samples[i].saturating_sub(samples[i - 1]) > threshold {
                result.push(i);
            }
        }
        result
    }

    /// The mean of every run of `k` consecutive samples. Empty when `k` is 0 or
    /// larger than the number of samples.
    pub fn moving_average(samples: &[u32], k: usize) -> Vec<f64> {
        let mut out = Vec::new();
        if k == 0 || k > samples.len() {
            return out;
        }
        for i in 0..samples.len() - k + 1 {
            let mut sum: u64 = 0;
            for j in i..i + k {
                sum += u64::from(samples[j]);
            }
            out.push(sum as f64 / k as f64);
        }
        out
    }

    /// Total milliseconds spent in each endpoint.
    pub fn total_by_endpoint(requests: &[Request]) -> HashMap<&str, u64> {
        let mut totals = HashMap::new();
        for i in 0..requests.len() {
            let endpoint = requests[i].endpoint.as_str();
            *totals.entry(endpoint).or_insert(0) += u64::from(requests[i].ms);
        }
        totals
    }

    /// The first request slower than `limit`, with its position.
    pub fn first_over(requests: &[Request], limit: u32) -> Option<(usize, &Request)> {
        let mut i = 0;
        while i < requests.len() {
            if requests[i].ms > limit {
                return Some((i, &requests[i]));
            }
            i += 1;
        }
        None
    }

    /// Parses lines of `endpoint ms`. A malformed line fails the whole report
    /// with its 1-based line number.
    pub fn parse(text: &str) -> Result<Vec<Request>, usize> {
        let lines: Vec<&str> = text.lines().collect();
        let mut requests = Vec::new();
        for i in 0..lines.len() {
            let Some((endpoint, ms)) = lines[i].split_once(' ') else {
                return Err(i + 1);
            };
            let Ok(ms) = ms.parse() else {
                return Err(i + 1);
            };
            requests.push(Request {
                endpoint: endpoint.to_string(),
                ms,
            });
        }
        Ok(requests)
    }
test_file:
  rust: |
    use exercise::*;

    fn requests() -> Vec<Request> {
        parse("/login 41\n/search 210\n/cart 95\n/search 180").expect("the fixture should parse")
    }

    #[test]
    fn spikes_are_reported_at_the_later_sample() {
        assert_eq!(spikes(&[12, 14, 13, 95, 15, 160], 50), vec![3, 5]);
        assert_eq!(spikes(&[], 50), Vec::<usize>::new());
        assert_eq!(spikes(&[7], 50), Vec::<usize>::new());
    }

    #[test]
    fn moving_average_covers_every_full_window() {
        assert_eq!(moving_average(&[12, 14, 13, 95], 2), vec![13.0, 13.5, 54.0]);
    }

    #[test]
    fn moving_average_is_empty_when_no_window_fits() {
        assert!(
            moving_average(&[1, 2, 3], 4).is_empty(),
            "k larger than the input"
        );
        assert!(moving_average(&[1, 2, 3], 0).is_empty(), "k of zero");
    }

    #[test]
    fn totals_are_summed_per_endpoint() {
        let requests = requests();
        let totals = total_by_endpoint(&requests);
        assert_eq!(totals.get("/search"), Some(&390));
        assert_eq!(totals.get("/login"), Some(&41));
        assert_eq!(totals.len(), 3);
    }

    #[test]
    fn first_over_finds_the_earliest_slow_request() {
        let requests = requests();
        let found = first_over(&requests, 100).map(|(i, r)| (i, r.endpoint.as_str()));
        assert_eq!(found, Some((1, "/search")));
        assert!(first_over(&requests, 500).is_none());
    }

    #[test]
    fn a_malformed_line_is_reported_by_number() {
        assert_eq!(parse("/login 41\n/search fast\n/cart 95").err(), Some(2));
        assert_eq!(parse("/login 41\nnospace").err(), Some(2));
        assert_eq!(parse("").map(|r| r.len()), Ok(0));
    }
forbid:
  - pattern: '\bfor\s+\w+\s+in\s+\w+\s*\.\.'
    message: "No range loops: iterate over the data, not over its positions."
  - pattern: '\bwhile\b'
    message: "No hand-counted `while` loops: an iterator adapter already knows where to stop."
  - pattern: '\w\[\s*[a-z_]\w*\s*([-+]\s*\w+\s*)?\]'
    message: "No indexing with a computed position (`v[i]`, `v[i - 1]`): let `windows`, `zip` or `enumerate` hand you the elements."
hints:
  - "`samples.windows(2).enumerate()` gives `(i, pair)` where `pair` is `[samples[i], samples[i + 1]]`; the spike is at `i + 1`."
  - "`windows(k)` yields nothing when `k` is larger than the slice, but panics when `k` is 0: keep a guard for that one case."
  - "`requests.iter().enumerate().find(...)` already returns `Option<(usize, &Request)>`. For `parse`, `text.lines().enumerate().map(...)` with a closure returning `Result<Request, usize>`, collected into `Result<Vec<_>, _>`, stops at the first bad line."
time_limit_ms: 3000
```

## Senior signals

- You read `for x in &v`, `&mut v` and `v` as `iter`, `iter_mut` and `into_iter`, and choose by what the loop needs to own.
- You know the iterator vocabulary well enough that an index loop has to justify itself, and you know the edge-case behaviour each adapter encodes (`windows` on short input, `zip` on unequal lengths, `max_by_key` on ties).
- You explain laziness by tracing one element through the chain, and you treat an unconsumed chain or a side-effecting `map` as a bug.
- You use `collect` deliberately: the annotation or turbofish chooses the result, and `Result<Vec<_>, _>` short-circuits.
- You can say when bounds checks cost (per-element lookups the optimiser cannot hoist, as in nested `Vec<Vec<T>>`, 7× measured here) and when they cost nothing (simple loops LLVM proves or hoists), and you profile before claiming either.
- You write a plain `for` loop when the body has side effects, early exits or `?`, and keep chains to one readable sentence.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```rust
    fn main() {
        let ms = [41, 210, 180, 95];
        let mut checked = 0;
        let first = ms
            .iter()
            .inspect(|_| checked += 1)
            .find(|&&m| m > 100);
        println!("{first:?} after {checked}");
    }
    ```
  options: ["`None after 4`", "`Some(210) after 2`", "`Some(210) after 4`", "`Some(180) after 3`"]
  answer: 1
  explanation: >-
    Iterators are lazy and pull one element at a time: `find` asks for 41 (rejected), then 210 (accepted) and stops, so the closure in `inspect` ran twice. A Python list comprehension would have processed all four before searching, which is where `after 4` comes from. 180 also exceeds 100 but comes later.
- q: |-
    What happens when you compile and run this?

    ```rust fails
    fn main() {
        let names = vec![String::from("ana"), String::from("bo")];
        for name in names {
            println!("{name}");
        }
        println!("{} names", names.len());
    }
    ```
  options: ["It fails: `name` must be written `&name` in the loop", "It fails: the loop moved `names` via `into_iter()`", "It prints both names, then panics on the empty vector", "It prints both names, then `2 names`"]
  answer: 1
  explanation: >-
    `for name in names` calls `IntoIterator::into_iter(names)`, which takes the vector by value and moves each `String` out, so `names` is unusable afterwards and the compiler reports E0382. Writing `for name in &names` iterates by shared reference and leaves the vector intact. In Python the loop would only read the list.
- q: >-
    A reviewer sees `ids.iter().map(|id| queue.push(*id));` in a pull request. rustc warned about it, and the author silenced the warning with `let _ = ...`. What does the line do?
  options: ["Nothing: no consumer ever pulls an item through the map", "It does not compile, because `push` returns `()`", "It pushes every id, since `let _` keeps the iterator alive", "It pushes the first id only, then the map is dropped"]
  answer: 0
  explanation: >-
    `map` only builds an adapter; the closure runs when something calls `next()`. Nothing does, so no id is pushed. `let _ =` drops the adapter at once and silences `unused_must_use`, which is why that suggestion keeps the bug. It compiles: a `Map` yielding `()` is a valid iterator. The fix is a `for` loop.
- q: >-
    Measured in release mode, an index loop summing a slice, an index-based dot product of two slices and the iterator versions of both ran at the same speed, while an index-based matrix multiply over `Vec<Vec<f32>>` was about 7 times slower than its iterator version. What explains the difference?
  options: ["Index loops are never vectorised by LLVM, whatever their shape", "`Vec<Vec<f32>>` is slower to index than `&[u32]` in any loop", "LLVM proved or hoisted the simple checks, but not the nested lookups", "Iterators skip bounds checks with `unsafe` code that indexing cannot use"]
  answer: 2
  explanation: >-
    In the simple loops LLVM proved `i < len` or compared lengths once before a vectorised loop, so the index versions cost nothing extra. In the nested case every `c[i][j]` re-reads a row and checks `j`, which LLVM could not hoist, so the loop stayed scalar with per-element checks; the iterator version takes each row as a slice once and vectorises. Index loops can vectorise, as the dot product showed, and the slowdown comes from the access pattern, not from the element type.
- q: |-
    Which change would a reviewer ask for here?

    ```rust
    pub fn report(latencies: &[u32], endpoints: &[&str]) -> Vec<String> {
        latencies
            .iter()
            .zip(endpoints)
            .map(|(ms, e)| format!("{e}: {ms} ms"))
            .collect()
    }
    ```
  options: ["Use `into_iter()`, so the strings are not borrowed", "Collect into a `String`, so that no `Vec` is allocated", "Replace `zip` with an index loop, which runs faster", "Pass one slice of `(endpoint, ms)` pairs instead of two"]
  answer: 3
  explanation: >-
    `zip` stops at the shorter input, so if the two slices ever differ in length the report silently drops rows, where the index loop it replaced would have panicked. Making the pair one value (a slice of structs or tuples) means a mismatch cannot be represented. Index loops are not faster here, `into_iter` on a slice still yields references, and the function's contract is one line per endpoint, which a `Vec<String>` expresses.
```
