---
slug: unsafe-and-ffi
title: "Unsafe and FFI: a contract, not an escape hatch"
description: Say exactly what an unsafe block permits and what it leaves checked, show why undefined behaviour that "works" proves nothing, keep every unsafe operation behind a sound, private-field API with SAFETY comments and Miri, and wrap a C library so that no caller can misuse it.
minutes: 55
difficulty: hard
tags: [rust, unsafe, ffi, soundness, miri, clippy, languages]
---
In Python, the dangerous code is somewhere else. A wrong pointer in a `ctypes` call or a reference-counting slip in a C extension crashes the interpreter with a segfault, and that is the end of it: the C code was the risky part, and your Python was not. Here is a small piece of a cache server's protocol code in that comfortable world:

```python
from enum import IntEnum

REQUESTS = 0


class Op(IntEnum):
    GET = 0
    PUT = 1
    DELETE = 2


def parse_command(buf: bytes) -> tuple[Op, str] | None:
    global REQUESTS
    REQUESTS += 1
    if not buf:
        return None
    return Op(buf[0]), buf[1:].decode()
```

Python checks everything here for you: `Op(7)` raises `ValueError`, `.decode()` raises `UnicodeDecodeError` on bytes that are not UTF-8, and the global counter cannot corrupt memory. Port it to Rust and the compiler objects to the global first:

```rust fails
static mut REQUESTS: u64 = 0;

pub fn count() {
    REQUESTS += 1;
}
```

```text
error[E0133]: use of mutable static is unsafe and requires unsafe block
 --> e0133.rs:4:5
  |
4 |     REQUESTS += 1;
  |     ^^^^^^^^ use of mutable static
  |
  = note: mutable statics can be mutated by multiple threads: aliasing violations or data races will cause undefined behavior
```

The first-month fix is to do what the message seems to ask, and while the keyword is out, to use it for the other two conversions as well:

```rust
static mut REQUESTS: u64 = 0;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Get = 0,
    Put = 1,
    Delete = 2,
}

/// One command off the wire: an op byte, then the key.
pub fn parse_command(buf: &[u8]) -> Option<(Op, &str)> {
    unsafe { REQUESTS += 1 };
    let (&op, key) = buf.split_first()?;
    if op > 2 {
        return None;
    }
    let op: Op = unsafe { std::mem::transmute(op) };
    let key = unsafe { std::str::from_utf8_unchecked(key) };
    Some((op, key))
}

pub fn requests() -> u64 {
    unsafe { REQUESTS }
}
```

It compiles without a single warning from rustc or clippy. Four threads each call it 100,000 times, then one command arrives with the key `caf\xe9` (Latin-1, not UTF-8) and is printed with `{:?}`:

```text
$ cargo run --example habit            # debug build
requests: 222094
thread 'main' (3604726) panicked at /rustc/48a229ceaefd4985c50990b14116b6d856af0985/library/core/src/fmt/mod.rs:2949:38:
end byte index 140 is out of bounds for string of length 4
Get "
$ cargo run --release --example habit
requests: 400000
thread 'main' (3604841) panicked at /rustc/48a229ceaefd4985c50990b14116b6d856af0985/library/core/src/fmt/mod.rs:2949:38:
end byte index 161 is out of bounds for string of length 4
Get "
[the "run with RUST_BACKTRACE=1" note after each panic cut]
```

The reviewer's comments:

1. **`unsafe` did not fix the error; it signed for it.** The compiler's note names the bug: four threads increment the counter, and debug builds lost between 178,000 and 259,000 of the 400,000 increments in four runs. The release build printed the right number in each of its runs, which is an accident of timing and code generation, not evidence: Miri, below, reports the race on the first conflicting access.
2. **`from_utf8_unchecked` moved the check, it did not remove the need for it.** The invalid key became a `&str` the standard library trusts, and the failure surfaced far away, inside `core::fmt`, with an index (140, or 161) that is not in the input at all.
3. **The `transmute` is correct today**, because of a range check three lines up that nothing ties to the enum. Remove or renumber a variant and forget the check, and the transmute produces an `Op` with no matching discriminant, which is undefined behaviour with no error at all.
4. **None of the three needed `unsafe`.** Each has a safe standard-library equivalent that costs nothing measurable, so the block buys risk and no speed.

## The idiom: no `unsafe` at all

```rust
static REQUESTS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Get,
    Put,
    Delete,
}

impl TryFrom<u8> for Op {
    type Error = u8;

    fn try_from(byte: u8) -> Result<Self, u8> {
        match byte {
            0 => Ok(Op::Get),
            1 => Ok(Op::Put),
            2 => Ok(Op::Delete),
            other => Err(other),
        }
    }
}

/// One command off the wire: an op byte, then the key.
pub fn parse_command(buf: &[u8]) -> Option<(Op, &str)> {
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    let (&op, key) = buf.split_first()?;
    let op = Op::try_from(op).ok()?;
    let key = std::str::from_utf8(key).ok()?;
    Some((op, key))
}
```

The same run prints `requests: 400000` in both builds, and `None` for the Latin-1 key. An atomic is the shared counter the compiler's note was pointing at (the lesson on [fearless concurrency](/learn/rust/concurrency-and-async/fearless-concurrency-for-real) covers orderings); the `match` in `TryFrom` is the range check, written next to the enum and naming each variant, so removing one is a compile error rather than an invalid value; `from_utf8` is the decode.

What did the safety cost? Measured with `rustc 1.98.1 -C opt-level=3` on a 32-thread Ryzen 9 9950X3D under WSL2, three runs of 50 million calls each through `std::hint::black_box`: `from_utf8` on the 7-byte key took 3.1 to 3.9 ns per call against 2.95 to 3.03 ns for `from_utf8_unchecked`, a difference smaller than the run-to-run noise. A relaxed `fetch_add` took 3.6 to 3.9 ns on one thread and 5.7 to 7.5 ns of wall time per increment with 4 or 16 threads hammering the same counter. That is the honest price of the fix, and nothing in a request handler notices it.

## What `unsafe` unlocks, and what it leaves on

The Rust Programming Language's chapter "Unsafe Rust" lists five "unsafe superpowers": dereference a raw pointer, call an unsafe function or method, access or modify a mutable static variable, implement an unsafe trait, and access the fields of a `union`. The Rust Reference's "Unsafety" page is the precise list and has grown with the language: it adds calling a safe function marked `#[target_feature]` from a function without those features, declaring an `extern` block, and applying an unsafe attribute.

That is all. The same chapter is explicit that `unsafe` "doesn't turn off the borrow checker or disable any of Rust's other safety checks". Types are still checked, lifetimes are still checked, and a borrow error is still an error:

```rust fails
fn main() {
    let mut v = vec![1, 2, 3];
    unsafe {
        let first = &v[0];
        v.push(4);
        println!("{first}");
    }
}
```

```text
warning: unnecessary `unsafe` block
 --> borrow.rs:3:5
  |
3 |     unsafe {
  |     ^^^^^^ unnecessary `unsafe` block

error[E0502]: cannot borrow `v` as mutable because it is also borrowed as immutable
 --> borrow.rs:5:9
  |
4 |         let first = &v[0];
  |                      - immutable borrow occurs here
5 |         v.push(4);
  |         ^^^^^^^^^ mutable borrow occurs here
6 |         println!("{first}");
  |                    ----- immutable borrow later used here
```

So the mental model is not "safety off". It is: inside this block you may perform a handful of operations whose preconditions the compiler cannot check, and by writing the keyword you assert that you checked them. The edition 2024 changes all push in that direction, making the assertion visible at the place it is made (each confirmed in the Edition Guide's Rust 2024 chapters):

| Edition 2024 change | Before | Now |
|---|---|---|
| "Unsafe extern blocks" | `extern "C" { … }` | `unsafe extern "C" { … }`; items inside may be marked `safe fn` or `unsafe fn` (default unsafe) |
| "Unsafe attributes" | `#[no_mangle]` | `#[unsafe(no_mangle)]`, also `export_name` and `link_section`: they can clash with any symbol in the process |
| "unsafe_op_in_unsafe_fn warning" | the body of an `unsafe fn` was one big unsafe block | the lint warns by default: unsafe operations inside need their own `unsafe { }` |
| "Disallow references to static mut" | a warning | `static_mut_refs` is deny by default: even `NAMES.len()` on a `static mut` is an error |
| "Unsafe functions" | `std::env::set_var` was safe | `set_var`, `remove_var` and `CommandExt::before_exec` are `unsafe` |

The `unsafe fn` change matters most in review. Before it, `unsafe fn` meant two things at once, "callers must uphold a contract" and "my body may do anything", and the second meaning hid unsafe operations in plain sight. Now an `unsafe fn` states a contract for its callers, and every operation inside that relies on it is marked again.

## Undefined behaviour: why "it works" proves nothing

The Reference's page "Behavior considered undefined" is the list every `unsafe` author is promising to avoid. The entries that turn up in service code:

- **Data races**: two threads, one location, at least one write, no synchronisation. The opening counter.
- **Dangling or misaligned pointers**: reading through a pointer to freed memory, or a `*const u32` at an odd address.
- **Breaking the aliasing rules**: a `&mut T` must be the only way to reach its target while it is live, and a `&T`'s target must not change (except inside `UnsafeCell`).
- **Invalid values**: a `bool` that is 3, a `char` above `char::MAX`, an enum with no matching discriminant, a null reference, uninitialised memory read as an integer.
- **Unwinding across a boundary that does not allow it**, which the FFI section returns to.

Undefined does not mean "crashes". It means the compiler optimises on the assumption that it never happens, so the program can do anything, and what it does can change with the optimisation level. Here is a function that receives two `&mut i32` and is handed the same one twice:

```rust
/// Two `&mut` to the same `i32`: the compiler may assume they differ.
#[inline(never)]
fn write_both(a: &mut i32, b: &mut i32) -> i32 {
    *a = 1;
    *b = 2;
    *a
}

fn main() {
    let mut x = 0;
    let p = &raw mut x;
    // UB: two live `&mut` to one place. (Do not do this.)
    let r = unsafe { write_both(&mut *p, &mut *p) };
    println!("returned {r}, x is now {x}");
}
```

```text
$ cargo run --example alias
returned 2, x is now 2
$ cargo run --release --example alias
returned 1, x is now 2
```

The debug build does what the C programmer in you expects. The release build returns 1 for a value that is 2: because two `&mut` cannot alias, the store through `b` cannot have changed `*a`, so `*a` is still the 1 it just wrote, and the reload is deleted. (`#[inline(never)]` stands in for "the function is large or in another crate"; inlined into `main`, the program happened to print 2 in both builds, which is the other half of the problem: whether UB shows depends on decisions you do not control.) Tests in debug mode pass, production runs release, and nothing in the source changed between the two.

The standard library draws a distinction you will need when you read safety documentation. Ralf Jung's ["Two Kinds of Invariants: Safety and Validity"](https://www.ralfj.de/blog/2018/08/22/two-kinds-of-invariants.html) (2018) separates the **validity invariant**, which the compiler relies on and which must hold at every moment (a `bool` is 0 or 1), from the **safety invariant**, which safe code relies on and which need only hold where safe code can see the value. A `str` is the textbook case: the standard library's `str` documentation says constructing a non-UTF-8 string slice "is not immediate undefined behavior, but any function called on a string slice may assume that it is valid UTF-8". The opening's Latin-1 key was exactly that: legal to create, fatal to format.

## Soundness: the module is the unit

The Rustonomicon's "Working with Unsafe" defines the property you are actually responsible for. A function or type is **sound** if safe code cannot cause undefined behaviour through it, whatever that safe code does. It follows that the `unsafe` block is not the unit of review. The block relies on facts, and those facts are established by ordinary safe code nearby, so the Nomicon concludes that "the only bullet-proof way to limit the scope of unsafe code is at the module boundary with privacy."

A fixed-capacity stack that skips bounds checks shows the mechanism:

```rust
    /// At most `N` values, stored inline: no heap allocation.
    pub struct InlineStack<T: Copy + Default, const N: usize> {
        items: [T; N],
        // Invariant: len <= N. Every unsafe block below relies on it, and only
        // code in this module can write the field.
        len: usize,
    }

    impl<T: Copy + Default, const N: usize> InlineStack<T, N> {
        pub fn new() -> Self {
            InlineStack { items: [T::default(); N], len: 0 }
        }

        /// Pushes `value`, or hands it back when the stack is full.
        pub fn push(&mut self, value: T) -> Result<(), T> {
            if self.len == N {
                return Err(value);
            }
            // SAFETY: len < N, checked just above, so the slot is in bounds.
            unsafe { *self.items.get_unchecked_mut(self.len) = value };
            self.len += 1;
            Ok(())
        }

        pub fn as_slice(&self) -> &[T] {
            // SAFETY: len <= N is the type's invariant: `new` starts it at 0,
            // `push` raises it only below N, and no other code can write it.
            unsafe { self.items.get_unchecked(..self.len) }
        }
    }
```

Trace the invariant `len <= N` for `N = 4`: `new` sets `len = 0` (holds). Each `push` either returns early at `len == 4` or writes slot `len` (0, 1, 2, 3: in bounds) and raises `len` to at most 4 (holds). `as_slice` reads `..len`, at most `..4` (in bounds). Every method preserves the invariant, so every `SAFETY` comment is true, and because `len` is private, those are all the methods there are.

Now make one change, to a line with no `unsafe` on it: `pub len: usize`. Safe code in another module writes `s.len = 6;` and calls `as_slice()`:

```rust
fn main() {
    let mut s = stack::InlineStack::<4>::new();
    s.len = 6; // safe code: no `unsafe` anywhere in this function
    println!("{:?}", s.as_slice());
}
```

```text
$ cargo run --release --example leaky
[0, 0, 0, 0, 6, 0]
$ cargo run --example leaky
thread 'main' (3604912) panicked at /rustc/48a229ceaefd4985c50990b14116b6d856af0985/library/core/src/slice/index.rs:492:32:
unsafe precondition(s) violated: slice::get_unchecked requires that the range is within the slice

This indicates a bug in the program. This Undefined Behavior check is optional, and cannot be relied on for safety.
thread caused non-unwinding panic. aborting.
```

The release build read past the four-element array into the `len` field stored after it: the 6 and the 0 are the two 32-bit halves of `len`. The debug build caught it because, since Rust 1.78, the standard library's checks on unsafe preconditions follow your own crate's debug-assertions setting (the release announcement, "Asserting unsafe preconditions"); in release they are gone, and the message says why you cannot rely on them. The bug is the word `pub`. That is the sense in which unsafe code must "trust *some* Safe code, but shouldn't trust *generic* Safe code" (the Nomicon again): it may trust the code inside its module, which you review together, and nothing outside it.

## The conventions: say why, every time

The standard library writes the contract down twice, and `core/src/str/converts.rs` in the 1.98.1 source shows both halves in two neighbouring functions (attributes and doc examples trimmed):

```text
pub const fn from_utf8(v: &[u8]) -> Result<&str, Utf8Error> {
    // FIXME(const-hack): This should use `?` again, once it's `const`
    match run_utf8_validation(v) {
        Ok(_) => {
            // SAFETY: validation succeeded.
            Ok(unsafe { from_utf8_unchecked(v) })
        }
        Err(err) => Err(err),
    }
}

/// # Safety
///
/// The bytes passed in must be valid UTF-8.
pub const unsafe fn from_utf8_unchecked(v: &[u8]) -> &str {
    // SAFETY: the caller must guarantee that the bytes `v` are valid UTF-8.
    // Also relies on `&str` and `&[u8]` having the same layout.
    unsafe { mem::transmute(v) }
}
```

- **A `# Safety` section on every `unsafe fn`** says what the *caller* must guarantee. It is the contract. Clippy's `missing_safety_doc` (in the `style` group, so on by default) flags a public `unsafe fn` without one.
- **A `// SAFETY:` comment on every `unsafe` block** says *why the preconditions hold here*. "Validation succeeded" is a proof, not a restatement. Clippy's `undocumented_unsafe_blocks` (in `restriction`, so off until you enable it) flags a block without one; `multiple_unsafe_ops_per_block` (also `restriction`) pushes toward one operation per block, so each comment covers exactly one proof.
- **Minimal blocks.** Wrap the operation, not the function, so the reader can see which line needs the proof.
- **`unsafe_code = "forbid"`** in `[lints.rust]`, or `#![forbid(unsafe_code)]` in the crate root, for every crate that needs none. `forbid` cannot be overridden by an inner `#[allow]`, so a new `unsafe` block requires a visible change to the crate's configuration, which is where you want that conversation to happen.

Even the standard library is not perfect: `Vec::pop` in `alloc/src/vec/mod.rs` has an `unsafe` block with no `SAFETY` comment in the same release. The conventions are a target the ecosystem holds itself to in review, and the lint is how a team makes them stick (the lesson on [clippy and CI](/learn/rust/tooling-and-production/clippy-rustfmt-and-ci) covers turning restriction lints on one at a time).

### This repository's unsafe, all of it

Ascend's workspace has exactly two `unsafe` blocks, and none of its crates sets `forbid(unsafe_code)`, which a reviewer could fairly ask for in `core`, `api` and `builder`. The first is in the grader, loading a WebAssembly module that Wasmtime compiled ahead of time:

```rust repo:crates/grader/src/sandbox.rs
    // SAFETY: deserialising trusts the file to be Wasmtime's own output.
    // These are written by `precompile_modules` at image build time, from
    // the same binary, into the read-only runtime directory.
    match unsafe { Module::deserialize_file(engine, &cwasm) } {
```

Read the comment against the contract. Wasmtime's documentation for `Module::deserialize_file` (51.0.1) says it is unsafe for two reasons: the bytes are only lightly validated, so a crafted file could trick Wasmtime into executing arbitrary code, and the file is memory-mapped and loaded lazily, so it must not change while the module lives. The comment answers both: the file was written by this same binary at image build time (trusted contents) into the read-only runtime directory (cannot change underneath). Where the second fact fails, for instance a mismatched Wasmtime version, the call returns an error and the code compiles from source instead. That is what a good `SAFETY` comment looks like: each precondition named and discharged by a fact about the system. The second block is in a test, and it is edition 2024's newly unsafe `set_var`:

```rust repo:crates/builder/tests/environment.rs
    // SAFETY: the only test in this binary, before any other thread starts.
    unsafe { std::env::set_var("ASCEND_BUILDER_CANARY", "secret-value") };
```

The repository also shows the other half of the habit: choosing a crate so you do not write `unsafe` yourself. The builder needs process groups and resource limits, which are system calls the standard library does not wrap:

```toml repo:Cargo.toml
# --- code building ---
# Process groups, resource limits and PR_SET_DUMPABLE for the toolchain
# processes the builder runs, without `unsafe`.
rustix = { version = "1", features = ["process"] }
```

## The tools

**Miri** is the Rust project's interpreter for checking unsafe code: it runs your program or test suite on an abstract machine that tracks every allocation, pointer and borrow, and stops at the first undefined behaviour with the line that caused it. It needs a nightly toolchain (`rustup +nightly component add miri`, then `cargo +nightly miri test`). On the opening program:

```text
$ cargo +nightly miri run
error: Undefined Behavior: Data race detected between (1) non-atomic write on thread `unnamed-1` and (2) non-atomic read on thread `unnamed-2` at alloc1
  --> src/main.rs:15:14
   |
15 |     unsafe { REQUESTS += 1 };
   |              ^^^^^^^^^^^^^ (2) just happened here
   |
help: and (1) occurred earlier here
  --> src/main.rs:15:14
   |
15 |     unsafe { REQUESTS += 1 };
   |              ^^^^^^^^^^^^^
   = help: this indicates a bug in the program: it performed an invalid operation, and caused Undefined Behavior
```

And on the aliasing example, where the debug build looked correct:

```text
error: Undefined Behavior: trying to retag from <521> for Unique permission at alloc212[0x0], but that tag does not exist in the borrow stack for this location
  --> src/main.rs:3:15
   |
 3 | fn write_both(a: &mut i32, b: &mut i32) -> i32 {
   |               ^ this error occurs as part of function-entry retag at alloc212[0x0..0x4]
   |
   = help: this indicates a potential bug in the program: it performed an invalid operation, but the Stacked Borrows rules it violated are still experimental
help: <521> was created by a SharedReadWrite retag at offsets [0x0..0x4]
  --> src/main.rs:13:33
   |
13 |     let r = unsafe { write_both(&mut *p, &mut *p) };
   |                                 ^^^^^^^
help: <521> was later invalidated at offsets [0x0..0x4] by a Unique retag
  --> src/main.rs:13:42
   |
13 |     let r = unsafe { write_both(&mut *p, &mut *p) };
   |                                          ^^^^^^^
```

(Run with Miri from nightly `1.102.0-nightly (fb83c26bd 2026-12-12)`, installed in a private `RUSTUP_HOME`. The paths read `src/main.rs` because each example was copied into its own crate to run.) The safe `idiom.rs` ran clean under Miri, all 400,000 increments. Know Miri's three limits. It only sees the paths your tests execute ("if Miri *does* catch a problem, you know there's a bug, but just because Miri *doesn't* catch a bug doesn't mean there isn't a problem", in the Book's "Using Miri to Check Unsafe Code"). It cannot run foreign code: on the FFI example below it stopped with `` unsupported operation: can't call foreign function `strdup` on OS `linux` ``. And it is slow: `idiom.rs`, 400,000 calls, took 127 seconds under Miri and under 0.01 seconds as a native debug build, so CI runs Miri on the crates and tests that contain `unsafe`, with small inputs, not on the whole workspace.

The rest of the kit, briefly. **Sanitizers** (`-Zsanitizer=address` or `thread` on nightly) instrument the native build, so they do cover FFI, at the cost of a nightly-only flag. **`cargo-geiger`** counts `unsafe` in your dependency tree ("Detects usage of unsafe Rust in a Rust crate and its dependencies"), which turns "how much unsafe do we ship?" into a number for the dependency review in the lesson on [workspaces and features](/learn/rust/tooling-and-production/cargo-workspaces-and-features). **`loom`** tests concurrent code by running a test "many times, permuting the possible concurrent executions" under the C11 memory model: the tool for anyone writing their own lock-free structure, which a service engineer should rarely be.

## The types you meet at the boundary

| Type | What it is | When a service engineer meets it |
|---|---|---|
| `*const T`, `*mut T` | A raw pointer: may be null, dangling or aliased; dereferencing is unsafe | FFI signatures; `&raw const x` / `&raw mut x` (stable since 1.82) make one without creating a reference first |
| `NonNull<T>` | A raw pointer that is never null, so `Option<NonNull<T>>` is pointer-sized | Owning a C handle (`CText` below); `Option<NonNull<_>>` matches a nullable C pointer |
| `MaybeUninit<T>` | Memory that may not yet hold a valid `T`; reading it is unsafe until you `assume_init` | Buffers filled by C or by I/O; the safe alternative is usually to zero-fill and measure whether that is really the cost |
| `ManuallyDrop<T>` | A `T` whose destructor will not run unless you call it | Handing ownership to C, then taking it back; `Box::into_raw` and `CString::into_raw` are the safer spellings |
| `UnsafeCell<T>` | The only legal way to mutate through a `&T` | Never directly: it is the root of `Cell`, `RefCell`, `Mutex` and atomics ([interior mutability](/learn/rust/ownership-in-practice/shared-ownership-and-interior-mutability)) |

## FFI: wrapping C so nobody can misuse it

A foreign function is the purest case of a contract the compiler cannot check: it cannot even see the other side. The declaration in an `unsafe extern "C"` block is your claim about the C signature, and a wrong one is undefined behaviour without any other mistake. The rules that matter:

- **`extern "C"` and `#[repr(C)]`.** The C calling convention for functions, and C's field order and padding for structs and enums. A Rust struct without `#[repr(C)]` has no guaranteed layout and must not cross the boundary by value or by pointer.
- **Strings.** `CString` owns a NUL-terminated copy for passing *to* C, and refuses interior NULs; `CStr` borrows a C string *from* C without copying.
- **Who frees.** Memory goes back to the allocator that produced it. The `CString::into_raw` documentation is blunt: the pointer must come back to Rust through `CString::from_raw`, and "one should *not* use the standard C `free()` function to deallocate this string." Memory C allocates, C frees, through its own API.
- **Panics stop at the boundary.** Since Rust 1.81, a panic that reaches an `extern "C"` function aborts the process ("Abort on uncaught panics in `extern "C"` functions" in the release post); before, it was undefined behaviour. The `-unwind` ABIs (`"C-unwind"`) exist for the rare boundary that must carry one.

Here is a complete wrapper around three C library functions, compiled and run natively. `strdup` returns `malloc`'d memory, so its result is owned by a type whose `Drop` calls `free`; `qsort` takes a Rust callback:

```rust
    unsafe extern "C" {
        /// `char *strdup(const char *s);` returns memory from `malloc`.
        fn strdup(s: *const c_char) -> *mut c_char;
        /// `void free(void *p);`
        fn free(p: *mut c_void);
        /// `void qsort(void *base, size_t n, size_t size, int (*cmp)(const void *, const void *));`
        fn qsort(
            base: *mut c_void,
            n: usize,
            size: usize,
            cmp: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int,
        );
        /// `pid_t getpid(void);` cannot fail and takes nothing to get wrong,
        /// so callers need no `unsafe`.
        safe fn getpid() -> c_int;
    }

    /// A string C allocated, which C must free: owned here, freed on drop.
    pub struct CText(NonNull<c_char>);

    impl CText {
        /// A copy of `s` in C's heap, or `None` when `malloc` fails.
        pub fn dup(s: &CStr) -> Option<CText> {
            // SAFETY: `s` is NUL-terminated and outlives the call; `strdup`
            // only reads it.
            let p = unsafe { strdup(s.as_ptr()) };
            NonNull::new(p).map(CText)
        }

        pub fn as_c_str(&self) -> &CStr {
            // SAFETY: the pointer came from `strdup`, so it is NUL-terminated,
            // and it stays valid until `drop`, which needs `&mut self`: the
            // returned borrow of `self` cannot outlive it.
            unsafe { CStr::from_ptr(self.0.as_ptr()) }
        }
    }

    impl Drop for CText {
        fn drop(&mut self) {
            // SAFETY: allocated by `strdup` (so by `malloc`), owned only by
            // this value, and freed exactly once, here.
            unsafe { free(self.0.as_ptr().cast()) };
        }
    }

    // SAFETY: a `CText` is the only owner of its allocation, and `malloc`'s
    // memory may be freed from any thread.
    unsafe impl Send for CText {}

    unsafe extern "C" fn compare_i32(a: *const c_void, b: *const c_void) -> c_int {
        // SAFETY: `sort_with_qsort` hands `qsort` a slice of `i32`, and qsort
        // calls this with two pointers to its elements.
        let (a, b) = unsafe { (*a.cast::<i32>(), *b.cast::<i32>()) };
        match a.cmp(&b) {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        }
    }

    /// Sorts with C's `qsort`. (Use `sort_unstable`: this is a demonstration.)
    pub fn sort_with_qsort(v: &mut [i32]) {
        // SAFETY: base, length and element size describe `v` exactly, and
        // `compare_i32` reads only `i32`s and cannot panic.
        unsafe {
            qsort(v.as_mut_ptr().cast(), v.len(), size_of::<i32>(), compare_i32);
        }
    }
```

```text
"ascend" has 6 bytes
Err(NulError(4, [104, 97, 108, 102, 0, 119, 97, 121]))
[-7, -7, 0, 19, 42]
true
```

Everything a caller sees is safe: `CText::dup` and `as_c_str`, `sort_with_qsort`, and `process_id` (which calls the `safe fn getpid` from the 2024-style block). RAII does the freeing, the borrow on `as_c_str` stops a caller holding the string past `drop`, and the type is not `Send` until the `unsafe impl` says why it may be, because `NonNull` makes the compiler assume the worst. It passes clippy with `pedantic` and `undocumented_unsafe_blocks` on. Note what `CString::new("half\0way")` did: it returned an error rather than silently truncating, which is the kind of check the wrapper exists to keep.

The callback is where panics meet the boundary. Put an `assert!` in a comparator and sort a slice containing a 0, inside `catch_unwind`:

```rust
unsafe extern "C" fn compare_ids(a: *const c_void, b: *const c_void) -> c_int {
    // SAFETY: `main` sorts a `[u32; 3]`, so both pointers are to its elements.
    let (a, b) = unsafe { (*a.cast::<u32>(), *b.cast::<u32>()) };
    assert!(a != 0 && b != 0, "0 is not a valid id"); // a panic inside a C callback
    a.cmp(&b) as c_int
}
```

```text
thread 'main' (3605057) panicked at examples/panic_ffi.rs:16:5:
0 is not a valid id
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

thread 'main' (3605057) panicked at /rustc/48a229ceaefd4985c50990b14116b6d856af0985/library/core/src/panicking.rs:225:5:
panic in a function that cannot unwind
stack backtrace:
  [... 46 frames cut; among them compare_ids, qsort_r and catch_unwind ...]
thread caused non-unwinding panic. aborting.
$ echo $?
134
```

`catch_unwind` never got the chance: the panic could not leave `compare_ids`, so the process aborted with SIGABRT (status 134). A callback that can fail must catch its own panic and turn it into a return value C understands, as the lesson on [errors as values](/learn/rust/errors-and-types/errors-as-values) says of every FFI edge.

For real libraries you do not write declarations by hand. **`bindgen`** "automatically generates Rust FFI bindings to C and C++ libraries" from their headers (it needs `libclang`), usually into a `-sys` crate of raw declarations, with a second crate holding the safe wrapper; **`cbindgen`** goes the other way, generating a C header for a Rust library.

**From Python, the boundary is PyO3.** Calling Rust from Python is the most likely FFI a Python engineer writes, and PyO3 exists so that you write almost none of the unsafe yourself. It models holding the GIL as a `Python<'py>` token that functions must receive, so touching Python objects without it is a compile error; it converts between Rust and Python types through its `FromPyObject` and `IntoPyObject` traits; it turns a Rust panic into a Python `PanicException` instead of aborting the interpreter; and `maturin` builds and publishes the wheel, optionally against the stable `abi3` ABI so one wheel serves many Python versions. WebAssembly is the same kind of boundary in a different place: a module's imports and exports are a foreign interface, which is how this platform's grader runs learner code inside Wasmtime.

## What the community settled on, and where it still argues

Settled: unsafe code lives behind safe APIs, in small modules, with `# Safety` docs and `// SAFETY:` comments; edition 2024 encoded most of that in defaults; Miri runs in CI for crates that contain `unsafe`; and an application crate reaches for a reviewed crate (`bytes`, `parking_lot`, `crossbeam`, `rustix`, `slab`, an arena crate) before it writes its own data structure on raw pointers. The Book's section "Creating a Safe Abstraction over Unsafe Code" teaches the same shape: a safe `split_at_mut` that asserts its index, then does the one thing the borrow checker cannot express inside an `unsafe` block.

Two arguments are still live.

**How much a performance gain justifies.** One camp, common in systems crates, uses `get_unchecked` and `MaybeUninit` wherever a profile shows a bounds check or a zero-fill. The other holds that the optimiser removes most bounds checks once the code is shaped right (iterators, slicing once before a loop, `assert!(i < v.len())` hoisted above it), so unchecked access is rarely needed and always a liability. The second camp is right for application code: the lesson on [performance and profiling](/learn/rust/tooling-and-production/performance-and-profiling) shows how to see whether a check survived. In this lesson's measurements the safe versions were within noise, and the second exercise's safe decoder compiles (`-C opt-level=3`) to 146 instructions against 141 for its unchecked original.

**Whether an `unsafe` block that relies on another module's correctness is acceptable.** The Nomicon's answer, trust some safe code but not generic safe code, leaves room for disagreement about how far "some" reaches. Strict reviewers want every invariant an `unsafe` block relies on to be enforced within the same module, so that review of the module is review of the proof.

This course's position:

1. **`#![forbid(unsafe_code)]` in every crate that does not need it**, which in a typical service is every crate.
2. **Where `unsafe` is needed, it lives in one small module** whose public API is safe, with private fields for every invariant, a `# Safety` section on every `unsafe fn`, and `undocumented_unsafe_blocks` turned on.
3. **Miri in CI on that module's tests**, plus a sanitizer run if it calls C.
4. **A measurement before any unsafe written for speed**, attached to the PR.

## When `unsafe` is the right tool

- **FFI.** There is no safe way to call C. Keep the declarations in a `-sys` module or crate and expose only the wrapper.
- **A data structure the borrow checker cannot express**: intrusive lists, a lock-free queue, a self-referential buffer. First look for the crate that already did it and has been under Miri and fuzzing for years. Write your own only when none fits, and budget for the review.
- **A measured hot path**, where a profile shows a bounds check or an initialisation that the optimiser could not remove, the safe restructurings have been tried, and the gain is worth a permanent review cost. The bar is a benchmark in the PR showing a difference that matters at the service level, not a nanosecond in a micro-benchmark.
- **A system call or platform API with no safe wrapper** (`rustix` and `nix` cover most of them; check first).

## How it fails in production

**Symptom: a rare segfault at start-up, in a backtrace inside `getenv`, on a thread doing DNS resolution.** Diagnosis: `main` called `std::env::set_var` after the Tokio runtime had started, while C code on another thread, such as the resolver behind a hostname lookup, read the environment. The C library's environment is not thread-safe, which is why edition 2024 made `set_var` and `remove_var` `unsafe`. Fix: set environment variables before any thread starts (this repository's test does it at the top of a one-test binary, and says so), or better, pass configuration as values instead of through the process environment.

**Symptom: a test suite that passes in debug and fails, or wrong numbers that appear, only in release builds.** Diagnosis: undefined behaviour the optimiser exploits, like the aliasing example: two `&mut` created from one raw pointer, a value read from uninitialised memory, a `transmute` to an enum with a byte the enum does not have. Fix: run the tests under Miri, which reports the line; then remove the `unsafe` or give the invariant a type that enforces it.

**Symptom: the process dies with SIGABRT (status 134) and "panic in a function that cannot unwind", or before Rust 1.81, memory corruption after a panic.** Diagnosis: a panic inside an `extern "C"` callback, such as an `unwrap` on a value C passed in. Fix: wrap the body of every callback in `catch_unwind` and return an error code, or make the callback infallible.

**Symptom: heap corruption reported far from the cause (`free(): invalid pointer`, a crash in a later allocation).** Diagnosis: memory freed by the wrong allocator, typically a `CString::into_raw` pointer passed to C's `free`, or a C-allocated buffer wrapped in a `Box` or `Vec`. Fix: one owner type per allocation, whose `Drop` calls the allocator that produced it (the `CText` pattern), and an AddressSanitizer run in CI for the FFI crate.

## What a reviewer flags

Use this as the checklist for any PR that adds `unsafe`:

- **Is it needed?** Name the safe alternative and its measured cost. `transmute` between integers and enums or byte arrays, `from_utf8_unchecked` on input, `get_unchecked` without a profile, and `static mut` are almost always replaceable.
- **Is there a `// SAFETY:` comment, and is it a proof?** It must name each precondition from the callee's `# Safety` section and the fact that discharges it. "Safe because we checked" without saying where is sent back.
- **What does the proof rely on, and can code outside the module change it?** Every such fact must be a private field or a local check. A `pub` field, or a `pub` method that can break the invariant, makes the API unsound even though the `unsafe` line is untouched.
- **Does every `pub unsafe fn` have a `# Safety` section**, and could it be a safe function with a check instead?
- **Is the block minimal?** One operation, one proof.
- **For FFI**: `#[repr(C)]` on every shared type, signatures checked against the header, an owner type with a `Drop` for every foreign allocation, no panic able to reach the boundary, `Send`/`Sync` impls justified from the library's documentation.
- **Is it tested under Miri** (or a sanitizer, for FFI), including the edge cases the `SAFETY` comment names?
- **Does the crate say `forbid(unsafe_code)`**, and if this PR lifts it, is that the conversation it should be?

## Exercises

```exercise
id: make-the-batch-sound
title: "Fix it: make a no-allocation batch sound"
prompt: |
  `EventBatch` keeps up to eight event ids inline so that recording an event never allocates, and it
  skips bounds checks with `get_unchecked`. Every `unsafe` block has a `SAFETY` comment, and every
  one of them depends on the invariant `len <= CAPACITY` and on `ids[..len]` being the recorded ids.
  Safe code can break both: one method does not keep the invariant, one checks the wrong bound, and
  one field lets any caller rewrite the length. The tests use only the public methods and fail
  before anything undefined can happen.

  Make the type sound: no public field may let code outside the module set the length, every method
  must keep the invariant, and every `SAFETY` comment must be true (clippy's
  `undocumented_unsafe_blocks` is on, so keep one on each block). Keeping the unchecked accesses is
  fine once they are justified; so is replacing them with checked indexing.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    /// How many event ids a batch holds before it is flushed.
    pub const CAPACITY: usize = 8;

    /// Event ids waiting to be flushed, kept inline so that recording an event
    /// never allocates.
    pub struct EventBatch {
        ids: [u64; CAPACITY],
        pub len: usize,
    }

    impl Default for EventBatch {
        fn default() -> Self {
            Self::new()
        }
    }

    impl EventBatch {
        pub fn new() -> Self {
            EventBatch {
                ids: [0; CAPACITY],
                len: 0,
            }
        }

        pub fn len(&self) -> usize {
            self.len
        }

        pub fn is_empty(&self) -> bool {
            self.len == 0
        }

        /// Records `id`, or hands it back when the batch is full.
        pub fn push(&mut self, id: u64) -> Result<(), u64> {
            if self.len == CAPACITY {
                return Err(id);
            }
            // SAFETY: len < CAPACITY, checked above.
            unsafe { *self.ids.get_unchecked_mut(self.len) = id };
            self.len += 1;
            Ok(())
        }

        /// The `i`th recorded id, or `None` past the end.
        pub fn get(&self, i: usize) -> Option<u64> {
            if i < CAPACITY {
                // SAFETY: i is in bounds.
                Some(unsafe { *self.ids.get_unchecked(i) })
            } else {
                None
            }
        }

        /// Keeps the first `len` ids. Like `Vec::truncate`, a `len` at or above
        /// the current length changes nothing.
        pub fn truncate(&mut self, len: usize) {
            self.len = len;
        }

        pub fn clear(&mut self) {
            self.len = 0;
        }

        pub fn as_slice(&self) -> &[u64] {
            // SAFETY: len <= CAPACITY.
            unsafe { self.ids.get_unchecked(..self.len) }
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn batch_of(ids: &[u64]) -> EventBatch {
        let mut batch = EventBatch::new();
        for &id in ids {
            batch
                .push(id)
                .expect("the test pushes at most CAPACITY ids");
        }
        batch
    }

    #[test]
    fn push_fills_the_batch_then_hands_the_id_back() {
        let mut batch = batch_of(&[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(batch.push(9), Err(9), "a full batch should refuse the id");
        assert_eq!(batch.len(), CAPACITY);
    }

    #[test]
    fn as_slice_holds_the_ids_in_order() {
        let batch = batch_of(&[10, 20, 30]);
        assert_eq!(batch.as_slice(), &[10, 20, 30]);
    }

    #[test]
    fn get_past_the_length_is_none() {
        let batch = batch_of(&[10, 20]);
        assert_eq!(batch.get(1), Some(20));
        assert_eq!(batch.get(2), None, "index 2 of a batch of 2 should be None");
        assert_eq!(batch.get(CAPACITY), None);
    }

    #[test]
    fn truncating_to_a_larger_length_changes_nothing() {
        let mut batch = batch_of(&[10, 20]);
        batch.truncate(100);
        assert_eq!(batch.len(), 2, "truncate(100) should leave 2 ids");
        assert_eq!(batch.as_slice(), &[10, 20]);
    }

    #[test]
    fn truncated_ids_are_gone() {
        let mut batch = batch_of(&[10, 20, 30]);
        batch.truncate(1);
        assert_eq!(batch.len(), 1);
        assert_eq!(batch.get(1), None, "id 20 was truncated away");
        assert_eq!(batch.as_slice(), &[10]);
    }

    #[test]
    fn a_push_after_truncate_reuses_the_slot() {
        let mut batch = batch_of(&[10, 20, 30]);
        batch.truncate(1);
        assert_eq!(batch.push(40), Ok(()));
        assert_eq!(batch.as_slice(), &[10, 40]);
    }

    #[test]
    fn clear_empties_the_batch() {
        let mut batch = batch_of(&[10, 20]);
        batch.clear();
        assert!(batch.is_empty());
        assert_eq!(batch.get(0), None, "a cleared batch has no id 0");
    }
lints: [clippy::undocumented_unsafe_blocks]
forbid:
  - pattern: '\bpub\s+len\s*:'
    message: "A public `len` lets any caller break `len <= CAPACITY`, which every unsafe block relies on. Keep it private."
hints:
  - "Read each `SAFETY` comment and ask which code establishes the fact it claims. If the answer is \"whoever writes the field\", the field must be private."
  - "`get` must refuse indices at or past the current length, not past the capacity: the slots above `len` hold ids that were truncated or never pushed."
  - "`Vec::truncate` only ever shrinks. `self.len.min(len)` keeps the invariant whatever the caller passes."
time_limit_ms: 3000
```

```exercise
id: parse-frames-without-unsafe
title: "Make it idiomatic: a frame parser with no unsafe"
prompt: |
  This decoder and encoder for a small binary protocol were written by someone who knew the C
  versions: an unchecked read for each byte, a `transmute` from the kind byte to the enum, an
  unaligned pointer read for the big-endian stream id, `from_utf8_unchecked` after an ASCII check,
  and a `transmute` to get the id's bytes. As far as anyone can tell it is sound, and every test
  passes. Every `unsafe` here also has a safe standard-library equivalent that compiles to about
  the same machine code.

  Remove every `unsafe` block: convert the kind byte with `TryFrom<u8>` (drop the `#[repr(u8)]` if
  you no longer need it), take the fixed header apart with a slice pattern or checked slicing, use
  the integer types' big-endian byte conversions, and let `str::from_utf8` do the decoding. A crate
  like this should start with `#![forbid(unsafe_code)]`.

  Done when the tests still pass, the compiler and clippy are quiet, and the word `unsafe` no longer
  appears in your file outside comments.
languages: [rust]
starter:
  rust: |
    //! Frames on an internal pub/sub link. Wire format:
    //! kind (1 byte) | stream id (4 bytes, big-endian) | topic length (1 byte) | topic (ASCII)

    #[repr(u8)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Kind {
        Ping = 1,
        Data = 2,
        Close = 3,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Frame<'a> {
        pub kind: Kind,
        pub stream: u32,
        pub topic: &'a str,
    }

    const HEADER: usize = 6;

    /// Reads one frame from the front of `buf`, or `None` if it is malformed.
    pub fn decode(buf: &[u8]) -> Option<Frame<'_>> {
        if buf.len() < HEADER {
            return None;
        }
        let kind = unsafe { *buf.get_unchecked(0) };
        if !(1..=3).contains(&kind) {
            return None;
        }
        let kind = unsafe { std::mem::transmute::<u8, Kind>(kind) };
        let stream = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(1).cast::<u32>()) };
        let stream = u32::from_be(stream);
        let len = usize::from(unsafe { *buf.get_unchecked(5) });
        if buf.len() < HEADER + len {
            return None;
        }
        let topic = unsafe { buf.get_unchecked(HEADER..HEADER + len) };
        if !topic.is_ascii() {
            return None;
        }
        let topic = unsafe { std::str::from_utf8_unchecked(topic) };
        Some(Frame {
            kind,
            stream,
            topic,
        })
    }

    /// The frame's bytes, or `None` if the topic is longer than 255 bytes or not ASCII.
    pub fn encode(frame: &Frame<'_>) -> Option<Vec<u8>> {
        let len = u8::try_from(frame.topic.len()).ok()?;
        if !frame.topic.is_ascii() {
            return None;
        }
        let mut out = Vec::with_capacity(HEADER + frame.topic.len());
        out.push(frame.kind as u8);
        out.extend_from_slice(&unsafe { std::mem::transmute::<u32, [u8; 4]>(frame.stream.to_be()) });
        out.push(len);
        out.extend_from_slice(frame.topic.as_bytes());
        Some(out)
    }
test_file:
  rust: |
    use exercise::*;

    #[test]
    fn decodes_a_data_frame() {
        let bytes = [2, 0, 0, 1, 2, 6, b'o', b'r', b'd', b'e', b'r', b's'];
        let frame = decode(&bytes);
        assert_eq!(
            frame,
            Some(Frame {
                kind: Kind::Data,
                stream: 258,
                topic: "orders",
            })
        );
    }

    #[test]
    fn every_kind_round_trips() {
        for kind in [Kind::Ping, Kind::Data, Kind::Close] {
            let frame = Frame {
                kind,
                stream: 0xDEAD_BEEF,
                topic: "billing.invoices",
            };
            let bytes = encode(&frame).expect("a short ASCII topic should encode");
            assert_eq!(decode(&bytes), Some(frame), "round trip of {kind:?}");
        }
    }

    #[test]
    fn the_stream_id_is_big_endian() {
        let frame = Frame {
            kind: Kind::Ping,
            stream: 0x0102_0304,
            topic: "",
        };
        assert_eq!(encode(&frame), Some(vec![1, 1, 2, 3, 4, 0]));
    }

    #[test]
    fn a_short_buffer_is_none() {
        assert_eq!(decode(&[]), None);
        assert_eq!(
            decode(&[2, 0, 0, 0, 1]),
            None,
            "five bytes is one short of a header"
        );
    }

    #[test]
    fn an_unknown_kind_is_none() {
        for kind in [0, 4, 255] {
            assert_eq!(decode(&[kind, 0, 0, 0, 1, 0]), None, "kind byte {kind}");
        }
    }

    #[test]
    fn a_topic_longer_than_the_buffer_is_none() {
        assert_eq!(decode(&[2, 0, 0, 0, 1, 9, b'a', b'b']), None);
    }

    #[test]
    fn a_non_ascii_topic_is_rejected_both_ways() {
        assert_eq!(decode(&[2, 0, 0, 0, 1, 2, 0xC3, 0xA9]), None, "é in UTF-8");
        assert_eq!(decode(&[2, 0, 0, 0, 1, 1, 0xFF]), None, "not UTF-8 at all");
        let frame = Frame {
            kind: Kind::Data,
            stream: 1,
            topic: "café",
        };
        assert_eq!(encode(&frame), None);
    }

    #[test]
    fn a_topic_over_255_bytes_does_not_encode() {
        let long = "x".repeat(256);
        let frame = Frame {
            kind: Kind::Data,
            stream: 1,
            topic: &long,
        };
        assert_eq!(encode(&frame), None);
    }
forbid:
  - pattern: '\bunsafe\b'
    message: "This parser needs no `unsafe`: each operation has a safe standard-library equivalent."
hints:
  - "`let &[kind, s0, s1, s2, s3, len, ref rest @ ..] = buf else { return None };` checks the length and names every header byte at once."
  - "`u32::from_be_bytes([s0, s1, s2, s3])` and `frame.stream.to_be_bytes()` are the two conversions. `rest.get(..usize::from(len))?` is the checked topic slice."
  - "`std::str::from_utf8(topic).ok()` decodes; an ASCII check on the result (or before it) keeps the protocol's rule."
time_limit_ms: 3000
```

## Senior signals

- You describe `unsafe` as a promise the author makes about preconditions the compiler cannot check, and you can list what it unlocks and what it leaves on, including the borrow checker.
- You call an API sound only if no safe caller can cause undefined behaviour through it, and you review the module that owns the invariant, not the `unsafe` line.
- You show undefined behaviour with Miri or a release-build difference rather than arguing about it, and you know Miri's limits: executed paths only, no foreign code.
- You know which edition 2024 changes touch unsafe code (`unsafe extern`, unsafe attributes, `unsafe_op_in_unsafe_fn`, `static_mut_refs`, `set_var`) and why each made a promise more visible.
- You wrap C behind an owner type with `Drop`, keep panics away from `extern "C"`, and know which allocator frees what.
- You set `forbid(unsafe_code)` by default and ask for a benchmark before accepting `unsafe` written for speed.

## Check yourself

```quiz
- q: |-
    What happens when you build this with edition 2024?

    ```rust fails
    static mut NAMES: Vec<String> = Vec::new();

    pub fn count() -> usize {
        unsafe { NAMES.len() }
    }
    ```
  options: ["It compiles: the `unsafe` block permits reading a `static mut`", "It compiles with a warning that `static mut` is discouraged", "It fails: a shared reference to a mutable static is denied", "It fails with E0133: only an `unsafe fn` may touch it"]
  answer: 2
  explanation: >-
    `len` takes `&self`, so the call creates a shared reference to the static. In edition 2024 the static_mut_refs lint is deny by default, and rustc reports "creating a shared reference to mutable static", because such a reference is undefined behaviour the moment anything mutates the static while it lives. In edition 2021 this was a warning. The unsafe block is present, so E0133 does not apply; the fix is an atomic, a Mutex or a OnceLock, not a different spelling of the same reference.
- q: |-
    A PR adds this public function to a library. What does the reviewer ask for?

    ```rust
    pub fn first_byte(s: &str) -> u8 {
        // SAFETY: callers pass a non-empty string.
        unsafe { *s.as_bytes().get_unchecked(0) }
    }
    ```
  options: ["Nothing more: the SAFETY comment documents the requirement", "An `#[inline]` attribute, so the compiler can prove the index", "Soundness: return `Option<u8>`, or make it an `unsafe fn` with `# Safety`", "A `catch_unwind` around the read in case the string is empty"]
  answer: 2
  explanation: >-
    Safe code can call first_byte(""), and then the unchecked read is out of bounds: the API is unsound, and the comment states a hope about callers rather than a proof. A SAFETY comment must cite a fact the function itself establishes. Either check (s.as_bytes().first().copied()) or move the obligation to the caller with an unsafe fn and a # Safety section. An out-of-bounds unchecked read does not panic, so catch_unwind has nothing to catch, and inlining proves nothing about callers it cannot see.
- q: >-
    Which of these is undefined behaviour the moment it happens, even if the value is never used afterwards?
  options: ["Reading a `static mut u64` by copy in a single-threaded program", "Calling `std::mem::transmute::<u8, bool>(3)`", "Creating a raw pointer to an allocation that was already freed", "Calling `str::from_utf8_unchecked` on bytes that are not UTF-8"]
  answer: 1
  explanation: >-
    A bool must be 0 or 1: that is its validity invariant, and producing any other value is immediate undefined behaviour. A non-UTF-8 str breaks only a safety invariant; the str documentation says constructing one is not immediate UB, though any function called on it may then misbehave. A dangling raw pointer is fine until it is dereferenced, and a copy read of a static mut with no other thread involved is allowed inside unsafe.
- q: >-
    On Rust 1.98, a Rust callback declared extern "C" is passed to C's qsort, and it panics on a bad element. The call to qsort is wrapped in std::panic::catch_unwind. What happens?
  options: ["The process aborts: the panic cannot unwind out of the callback", "`catch_unwind` returns `Err` and the program continues", "Undefined behaviour: the unwind corrupts qsort's stack frames", "It does not compile: extern functions may not contain panics"]
  answer: 0
  explanation: >-
    Since Rust 1.81 a panic that reaches the edge of a non-unwind ABI such as "C" aborts the process, with "panic in a function that cannot unwind" and SIGABRT (status 134). catch_unwind never sees it. Before 1.81 unwinding through C frames was undefined behaviour, which is the soundness hole the change closed. A callback that can fail must catch its own panic and return a value C understands.
- q: |-
    Reviewing this type, which line do you flag as the soundness bug?

    ```rust
    pub struct Ring {
        pub len: usize,
        buf: [u8; 16],
    }

    impl Ring {
        pub fn as_slice(&self) -> &[u8] {
            // SAFETY: len <= 16.
            unsafe { self.buf.get_unchecked(..self.len) }
        }
    }
    ```
  options: ["`pub len`, because safe code can set it above 16", "The `unsafe` block, because `as_slice` must be an `unsafe fn`", "The SAFETY comment, which belongs in a `# Safety` doc section", "`buf`, which should be public so callers can check the bound"]
  answer: 0
  explanation: >-
    The unsafe block relies on len <= 16, and a public field lets any safe code anywhere set ring.len = 100, after which as_slice reads past the array. The fix is a private field and methods that keep the invariant: privacy is what limits the scope of unsafe code to a module. Making as_slice an unsafe fn would push the burden onto every caller for no reason, and the comment is correctly placed on a block.
- q: >-
    A Rust library hands a C caller a string made with CString::into_raw, and the C code later calls free() on it. What is wrong?
  options: ["Nothing, as long as C does not change the string's length", "It leaks: free() releases the bytes but not the CString", "Nothing: on Linux both sides allocate with malloc", "It is undefined: the pointer must return to `CString::from_raw`"]
  answer: 3
  explanation: >-
    Memory goes back to the allocator that produced it. The CString::into_raw documentation says the pointer must be reconstituted with CString::from_raw to be deallocated, and that one should not use C's free(). Rust's global allocator need not be malloc (a service may install jemalloc or mimalloc), and even when it is, the contract is the API's. Export a my_lib_free_string function that calls from_raw, and document it as the only way to release the string.
```
