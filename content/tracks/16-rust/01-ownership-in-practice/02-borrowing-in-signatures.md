---
slug: borrowing-in-signatures
title: "Borrowing in signatures: what a function promises its caller"
description: Design any function's parameter and return types and defend them, from &str and &[T] over &String and &Vec<T>, through taking ownership on purpose, impl AsRef and Into and what they cost, Cow for the usually-borrowed case, Option<&T>, to reading a signature's lifetimes as a promise about what the result borrows.
minutes: 50
difficulty: medium
tags: [rust, ownership, borrowing, lifetimes, cow, api-design, clippy, languages]
---
In Python a function's parameters are all the same kind of thing: a reference to an object the caller also holds.

```python
import html


def find_user(users, email):
    for user in users:
        if user.email.lower() == email.strip().lower():
            return user
    return None


def display_name(user):
    return user.nickname or user.name


def set_nickname(user, nickname):
    user.nickname = nickname


def greeting(user, template=None):
    template = template or "Hello, {name}!"
    return template.replace("{name}", html.escape(display_name(user)))


def load_avatar(path):
    with open(path, "rb") as f:
        return f.read()
```

Whether `find_user` keeps the list, whether the `User` it returns is the one in the list or a copy, whether `set_nickname` may hold on to `nickname`: the signatures cannot say. You read the bodies, and you trust that nobody changes them.

Rust makes every one of those answers part of the type, which means a first port has to guess, and guesses come out like this:

```rust
use std::fs;
use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct User {
    pub id: u64,
    pub email: String,
    pub name: String,
    pub nickname: Option<String>,
}

pub fn find_user(users: &Vec<User>, email: String) -> Option<User> {
    for user in users {
        if user.email.to_lowercase() == email.trim().to_lowercase() {
            return Some(user.clone());
        }
    }
    None
}

pub fn display_name(user: &User) -> &String {
    match &user.nickname {
        Some(nickname) => nickname,
        None => &user.name,
    }
}

pub fn set_nickname(user: &mut User, nickname: &String) {
    user.nickname = Some(nickname.clone());
}

pub fn greeting(user: &User, template: &Option<String>) -> String {
    let template = match template {
        Some(t) => t.clone(),
        None => "Hello, {name}!".to_string(),
    };
    template.replace("{name}", &escape_html(display_name(user)))
}

pub fn escape_html(text: &String) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn load_avatar(path: &PathBuf) -> io::Result<Vec<u8>> {
    fs::read(path)
}

fn main() {
    let users = vec![User {
        id: 1,
        email: "ana@example.com".to_string(),
        name: "Ana <admin>".to_string(),
        nickname: None,
    }];
    if let Some(mut user) = find_user(&users, " Ana@Example.com".to_string()) {
        set_nickname(&mut user, &"ana & co".to_string());
        println!("{}", greeting(&user, &None));
    }
    println!("{:?}", users[0].nickname);
    println!("{}", load_avatar(&PathBuf::from("avatars/1.png")).is_err());
}
```

```text
Hello, ana &amp; co!
None
true
```

The second line is a bug. `find_user` returned a copy, `set_nickname` changed the copy, and the user in the list never got a nickname. The Python version changes the user in the list. The reviewer's comments are all about signatures:

1. **`find_user` returns a clone.** The caller cannot tell that changing the result changes nothing. It also takes `email: String` only to read it, so every caller allocates to ask, and it lowercases both sides on every comparison: two allocations per user scanned.
2. **`display_name` returns `&String`.** The caller can do nothing with a `&String` it could not do with a `&str`, and the signature now promises that a `String` is stored somewhere.
3. **`set_nickname` borrows what it keeps,** then clones it. A caller with a `String` to spare still pays for a copy.
4. **`greeting` takes `&Option<String>`.** A caller holding `Option<&str>`, or just a literal, must build an `Option<String>` to call it.
5. **`escape_html` takes `&String` and always returns a new `String`.** It cannot be called with a literal, and it allocates three times even when there is nothing to escape, which is almost always.
6. **`load_avatar` takes `&PathBuf`.** A caller with a `&str` or a `&Path` must allocate a `PathBuf` first.

Clippy's default lints flag two of these (`ptr_arg` on the two `&String` parameters); its pedantic group adds `needless_pass_by_value` on `email`. The rest is judgement, and the judgement has a method.

## Parameters: borrow the least specific thing that works

A parameter type is a demand on every caller. The smallest demand that lets the function do its job is the right one:

| The function needs to | Take | Not |
|---|---|---|
| Read text | `&str` | `&String`, `String` |
| Read a sequence | `&[T]` | `&Vec<T>`, `Vec<T>` |
| Read a path | `&Path` (or `impl AsRef<Path>`, below) | `&PathBuf`, `&str` |
| Read one value behind a box | `&T` | `&Box<T>` |
| Change elements in place, not the length | `&mut [T]` | `&mut Vec<T>` |
| Append, or change the length | `&mut Vec<T>`, `&mut String` | (here the specific type is the point) |
| Keep it | `String`, `Vec<T>`, `PathBuf` by value | `&str` plus `.to_string()` |
| Read a small `Copy` value | `u64`, `char`, a small `Copy` struct | `&u64` |

The mechanism that makes the borrowed forms free for callers is **deref coercion**. The Rust Reference ("Type coercions") lists, among the coercions the compiler applies at a function argument, `&T` to `&U` when `T` implements `Deref<Target = U>`. `String` derefs to `str`, `Vec<T>` to `[T]`, `PathBuf` to `Path` and `Box<T>` to `T`, so a caller passing `&my_string` to a `&str` parameter needs no conversion at all: the compiler reads the pointer and length out of the `String` header and passes those. Nothing is allocated or copied.

The reverse does not exist. A `&str` cannot become a `&String`, because a `&String` points at a `String` header (pointer, capacity, length) that must live somewhere, and a literal or a slice of a request has no such header:

```rust fails
pub fn escape_html(text: &String) -> String {
    text.replace('<', "&lt;")
}

fn main() {
    println!("{}", escape_html("<admin>"));
}
```

```text
error[E0308]: mismatched types
 --> examples/e0308.rs:6:32
  |
6 |     println!("{}", escape_html("<admin>"));
  |                    ----------- ^^^^^^^^^ expected `&String`, found `&str`
  |                    |
  |                    arguments to this function are incorrect
  |
  = note: expected reference `&String`
             found reference `&'static str`
```

So `&String` excludes callers for nothing in return, and adds a second pointer hop inside the function besides. The Rust Programming Language makes the same argument in "String Slices as Parameters" (chapter 4): a more experienced Rustacean writes `&str` because the function then works on both `&String` and `&str`. Clippy's `ptr_arg` (style, warns by default) flags `&String`, `&Vec`, `&PathBuf` and `Cow` parameters, and `borrowed_box` (complexity, warns by default) flags `&Box<T>`. Both are on in a plain `cargo clippy`, which is why the port drew two warnings; `ptr_arg` stays quiet in some cases (here, `&Vec<User>` and `&PathBuf`), so the review still has to look.

## Taking ownership on purpose

The other half of the rule is about parameters the function keeps. The Rust API Guidelines' C-CALLER-CONTROL ("Caller decides where to copy and place data") says it both ways: a function that needs ownership of an argument should take ownership rather than borrow and clone, and a function that does not need ownership should borrow rather than take ownership and drop it. The port's `set_nickname` breaks the first half and its `find_user` the second.

```rust
pub fn set_nickname(user: &mut User, nickname: String) {
    user.nickname = Some(nickname);
}
```

Taking `String` does not make the function more expensive for anyone. A caller who has a `String` it no longer needs moves it in, and the bytes are never copied. A caller who wants to keep its copy writes `nickname.clone()` at the call site, where the cost is visible to whoever reads that code. The borrowed-then-cloned version made every caller pay for the copy, including the ones that were about to drop the original.

"Needs ownership" covers more than storing. A function needs ownership when it:

- **stores the value**, in a struct, a collection or a channel;
- **sends it to another thread or task**, which may outlive the caller, so the value must be `'static`;
- **transforms it and returns it**, reusing the buffer:

```rust
pub fn shout(mut text: String) -> String {
    text.make_ascii_uppercase();
    text
}

fn main() {
    let status = String::from("deploy finished");
    println!("{}", shout(status)); // the same heap buffer, uppercased in place
}
```

```text
DEPLOY FINISHED
```

- **consumes it so that it cannot be used again**: `fn send(self)` on a request builder, or `settle(self)` on a budget reservation, where using it twice would be a bug. That is ownership as a correctness tool, and [making illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable) builds whole APIs on it.

Clippy's `needless_pass_by_value` (pedantic, off by default) finds owned parameters the body never consumes. Nothing finds the opposite case, a borrow followed by `.to_string()` or `.clone()` of the same value, so reviewers look for that one by eye.

## `impl AsRef<Path>` and `impl Into<String>`: who pays for convenience

A generic parameter widens the set of callers further. `std::fs::read` takes `P: AsRef<Path>`, so `fs::read("a.png")`, `fs::read(path_buf)` and `fs::read(&path)` all work; `Command::arg` takes `AsRef<OsStr>` and `PathBuf::push` takes `AsRef<Path>`. A constructor taking `impl Into<String>` accepts a literal or an owned `String`, allocating only for the literal. The Rust API Guidelines encourage this in C-GENERIC ("Functions minimize assumptions about parameters by using generics"). The convenience has three costs.

**Each type a caller passes gets its own copy of the function.** Generic functions are monomorphised: compiled once per concrete type. A path-taking function with a modest body (it counts the non-comment lines of a file's text and formats a message), called with `&str`, `String`, `&Path` and `&PathBuf`, measured with `nm` in a release build on `rustc 1.98.1`: three copies of the body survived in the binary, 374 to 419 bytes each, 1,174 bytes in all (the `&str` and `&Path` copies compiled to identical code and were merged). The standard library's own fix is to make the generic part a one-line shim around a non-generic inner function. `std::fs::read` is written exactly this way, and the Rust Performance Book shows it in "Compile Times" under "LLVM IR". Applied to the same function:

```rust
#[inline(never)]
pub fn count_inner<P: AsRef<Path>>(path: P, text: &str) -> (String, usize) {
    #[inline(never)]
    fn inner(path: &Path, text: &str) -> (String, usize) {
        let mut n = 0;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            n += 1;
        }
        (format!("{}: {n} lines", path.display()), n)
    }
    inner(path.as_ref(), text)
}
```

That left one 374-byte body and shims of 5 to 96 bytes, 498 bytes in all. Per function this is small; across a codebase where every helper is generic, it is compile time and binary size, which is why the Performance Book files it under compile times.

**Inference stops at a generic parameter.** A caller who writes `.into()` to "convert to whatever the function wants" gives the compiler nothing to infer from:

```rust fails
pub struct Tracker {
    titles: Vec<String>,
}

impl Tracker {
    pub fn add(&mut self, title: impl Into<String>) {
        self.titles.push(title.into());
    }
}

fn main() {
    let mut tracker = Tracker { titles: Vec::new() };
    let draft: &str = "Rotate the TLS certificate";
    tracker.add(draft.trim().into());
    println!("{}", tracker.titles.len());
}
```

```text
error[E0283]: type annotations needed
  --> examples/err_into.rs:14:30
   |
14 |     tracker.add(draft.trim().into());
   |             ---              ^^^^
   |             |
   |             required by a bound introduced by this call
   |
   = note: the type must implement `Into<String>`
note: required by a bound in `Tracker::add`
  --> examples/err_into.rs:6:39
   |
 6 |     pub fn add(&mut self, title: impl Into<String>) {
   |                                       ^^^^^^^^^^^^ required by this bound in `Tracker::add`
```

(The compiler goes on to suggest removing the `.into()`, which is the fix.) In the same way, a wrong argument produces an error about a trait bound, "the trait `AsRef<Path>` is not implemented for `u64`", where a concrete `&Path` parameter produces "expected `&Path`, found `u64`".

**`impl Into<String>` hides the allocation.** With `title: String`, a caller holding a `&str` writes `.to_string()` and sees the copy. With `impl Into<String>`, the copy happens inside, invisibly, which is the borrowed-then-cloned pattern again with nicer call sites.

This course's position: use `impl AsRef<Path>` (or `AsRef<OsStr>`, `AsRef<[u8]>`) on public functions whose callers come with many path-like types, following the standard library, and keep the body in an inner function when it is longer than a few lines. Use `impl Into<String>` sparingly, in constructors and builders of public APIs where call-site noise matters more than the hidden copy. Inside a crate, take `&str`, `&Path` or `String` and let call sites say what they do. The guidelines leave room for this: C-GENERIC lists code size and signature verbosity among the costs of generics.

## `Cow<'_, str>`: borrowed on the common path

Some functions usually return their input unchanged and occasionally build something new. Escaping is the classic case: most display names contain no `&`, `<` or `>`. Returning `String` forces an allocation for every call; returning `&str` is impossible when something had to be escaped. `std::borrow::Cow` ("clone on write") is the type for "borrowed, unless I had to make a new one":

```rust
pub fn escape_html(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>']) {
        return Cow::Borrowed(text);
    }
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            c => escaped.push(c),
        }
    }
    Cow::Owned(escaped)
}
```

A `Cow<str>` derefs to `&str`, so callers use it like one (`&escape_html(name)` passes straight to a `&str` parameter), and `.into_owned()` gives a `String` when the caller needs to keep it. The standard library uses the same shape for `String::from_utf8_lossy`, which returns `Cow<'_, str>`: borrowed when the bytes were already valid UTF-8, owned when invalid sequences had to be replaced.

Measured on 100,000 display names, best of nine passes, `rustc 1.98.1` in release mode on the Ryzen 9 9950X3D under WSL2, three runs:

| Escaping function | 1 name in 50 needs escaping | Every name needs escaping |
|---|---|---|
| Three `replace` calls, returning `String` (the port) | 79–86 ns, 3.06 allocations | 166–175 ns, 6.00 allocations |
| One pass, returning `String` | 59–64 ns, 1.02 allocations | 81–82 ns, 2.00 allocations |
| Scan, then one pass, returning `Cow<str>` | 20–23 ns, 0.04 allocations | 64–85 ns, 2.00 allocations |

On realistic input the `Cow` version is about three times faster than the best `String` version and allocates 25 times less. When every input needs work, it costs the same as the `String` version within this machine's noise: the extra scan is cheap next to an allocation. (The two allocations per escaped name are the buffer growing past its initial capacity; sizing it better would make them one.)

`Cow` earns its place in a return type when the borrowed case is common and the function is called often: escaping, normalising, decoding, trimming-and-maybe-lowercasing. It does not when the function almost always allocates, or when the caller will immediately call `.into_owned()` anyway. In a struct field, `Cow<'a, str>` gives the struct a lifetime parameter, with everything that brings; [structs that hold borrows](/learn/rust/ownership-in-practice/structs-that-hold-borrows) weighs that.

## `Option<&T>`, not `&Option<T>`

`greeting(user, template: &Option<String>)` demands that the caller own a `String` inside an `Option` somewhere. `Option<&str>` asks only for "maybe some text":

```rust
pub fn greeting(user: &User, template: Option<&str>) -> String {
    let template = template.unwrap_or("Hello, {name}!");
    template.replace("{name}", &escape_html(display_name(user)))
}
```

Callers pass `None`, `Some("Hi {name}")`, or, from an `Option<String>` they own, `stored.as_deref()`. `as_ref()` turns `&Option<T>` into `Option<&T>`, and `as_deref()` goes one step further, to `Option<&str>` from `Option<String>` or `Option<&[T]>` from `Option<Vec<T>>`. `Option<&T>` is also one pointer wide, with `None` stored as a null pointer (Rust essentials measured `Option<&i32>` at 8 bytes). Clippy's `ref_option` (pedantic, off by default) flags `&Option<T>` in parameters and returns, but by default not on exported functions (its `avoid-breaking-exported-api` setting), so it said nothing about the public `greeting`. The same reasoning gives `display_name` its return type: `user.nickname.as_deref().unwrap_or(&user.name)` returns `&str`, borrowed from whichever field was chosen.

## What a return type promises

| Return | Promises the caller | Use when |
|---|---|---|
| `T`, `String`, `Vec<T>` | It owns the result and may keep, change or send it | The function computed something new |
| `&T`, `&str`, `&[T]` tied to `&self` | A view, valid until the owner is changed or dropped | Getters, lookups, anything already stored |
| `Option<&T>` | A view that may be absent | Lookups that can miss |
| `impl Iterator<Item = &T>` | Items produced lazily, nothing collected | Filtered or mapped views over stored data |
| `Cow<'_, T>` | Borrowed or owned, decided at run time | Usually-unchanged transformations |

Returning `&String` or `&Vec<T>` is the parameter smell in the other direction. The caller gains nothing (apart from `capacity()`, every read-only method of `String` is a method of `str`), and the signature now promises a storage type. Changing the field to `Box<str>`, `Arc<str>` or a `VecDeque` breaks every caller, while `&str` and `&[T]` survive those changes. No default lint flags these returns; reviewers do.

Returning an iterator avoids the collection entirely, and since the 2024 edition the signature stays short: a return-position `impl Trait` automatically captures every lifetime in scope (the Rust Reference, "Impl trait", under "Capturing", notes that earlier editions did not do this for lifetimes on free functions and inherent methods, which is why older code writes `+ '_`):

```rust
pub struct Task {
    pub id: u64,
    pub done: bool,
}

pub struct Tracker {
    tasks: Vec<Task>,
}

impl Tracker {
    pub fn open(&self) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(|t| !t.done)
    }
}

fn main() {
    let tracker = Tracker {
        tasks: vec![Task { id: 1, done: false }, Task { id: 2, done: true }],
    };
    let ids: Vec<u64> = tracker.open().map(|t| t.id).collect();
    println!("{ids:?}");
}
```

```text
[1]
```

[Iterators over indices](/learn/rust/ownership-in-practice/iterators-over-indices) covers when an iterator return beats a `Vec`, and writing your own.

## Lifetimes in signatures: what the result borrows from

A reference in a return type borrows from something, and the signature must say what. Most of the time the compiler infers it with three elision rules (The Rust Programming Language, chapter 10, "Lifetime Elision"; the Rust Reference, "Lifetime elision"):

1. Each reference parameter gets its own lifetime.
2. If there is exactly one input lifetime, every elided output lifetime is that one.
3. If one of the inputs is `&self` or `&mut self`, every elided output lifetime is `self`'s.

Rule 2 covers `display_name(user: &User) -> &str` and `escape_html(text: &str) -> Cow<'_, str>`: one input, so the result borrows from it. Rule 3 covers every getter. When neither applies, elision gives up, and the error says exactly why:

```rust fails
pub struct User {
    pub email: String,
    pub name: String,
}

pub fn find_user(users: &[User], email: &str) -> Option<&User> {
    users.iter().find(|u| u.email.eq_ignore_ascii_case(email.trim()))
}
```

```text
error[E0106]: missing lifetime specifier
 --> examples/e0106.rs:6:57
  |
6 | pub fn find_user(users: &[User], email: &str) -> Option<&User> {
  |                         -------         ----            ^ expected named lifetime parameter
  |
  = help: this function's return type contains a borrowed value, but the signature does not say whether it is borrowed from `users` or `email`
help: consider introducing a named lifetime parameter
  |
6 | pub fn find_user<'a>(users: &'a [User], email: &'a str) -> Option<&'a User> {
  |                 ++++         ++                 ++                 ++
```

The suggested fix compiles, and it over-promises. Tying `email` to `'a` tells every caller that the result borrows from the email too, so a caller cannot look a user up with a temporary `String` and keep the result. The honest signature names only what the result really borrows from:

```rust
pub fn find_user<'a>(users: &'a [User], email: &str) -> Option<&'a User> {
    let email = email.trim();
    users.iter().find(|u| u.email.eq_ignore_ascii_case(email))
}
```

Read it as a promise: "the user I return lives in `users`; `email` is only looked at." That is the reading to practise. A lifetime in a signature never changes how long anything lives; it states which input the output is a view into, so the caller knows what it must keep alive.

Rule 3 has a trap. In a method, every elided output borrows from `self`, even when the code returns something else:

```rust fails
pub struct User {
    pub name: String,
    pub nickname: Option<String>,
}

impl User {
    pub fn label(&self, fallback: &str) -> &str {
        match &self.nickname {
            Some(nickname) => nickname,
            None if self.name.is_empty() => fallback,
            None => &self.name,
        }
    }
}
```

```text
error: lifetime may not live long enough
  --> examples/elide_trap.rs:8:9
   |
 7 |       pub fn label(&self, fallback: &str) -> &str {
   |                    -                - let's call the lifetime of this reference `'1`
   |                    |
   |                    let's call the lifetime of this reference `'2`
 8 | /         match &self.nickname {
 9 | |             Some(nickname) => nickname,
10 | |             None if self.name.is_empty() => fallback,
11 | |             None => &self.name,
12 | |         }
   | |_________^ method was supposed to return data with lifetime `'2` but it is returning data with lifetime `'1`
```

The result can come from `self` or from `fallback`, so both must share the output's lifetime: `fn label<'a>(&'a self, fallback: &'a str) -> &'a str`. The compiler's own suggestion here names only `fallback`, which would then fail on the arms that return `self`'s fields. Write the lifetimes where elision cannot express the truth, and nowhere else: clippy's `needless_lifetimes` (complexity, warns by default) flags lifetimes that elision would have inferred anyway.

## `Copy` types go by value

`u64`, `bool`, `char`, a `(u32, u32)` or a small `#[derive(Clone, Copy)]` struct of a few words is cheaper to pass by value than by reference: it travels in registers, and the callee does not chase a pointer. Clippy's `trivially_copy_pass_by_ref` (pedantic) flags `&u64`-style parameters, and `large_types_passed_by_value` (pedantic) flags the opposite, a large `Copy` type passed by value. C-CALLER-CONTROL adds one more note: use `Copy` as a bound only when it is truly required, not as a way of saying "this should be cheap".

## What the community settled on, and where it still argues

The settled part is broad, and you have now seen each source: `&str` and `&[T]` parameters (The Rust Programming Language, "String Slices as Parameters"; clippy's `ptr_arg` and `borrowed_box`, both on by default); ownership taken when it is needed and not otherwise (the API Guidelines' C-CALLER-CONTROL; clippy's `needless_pass_by_value`); `Option<&T>` over `&Option<T>` (clippy's `ref_option`); `Cow` where the standard library itself uses it; lifetimes written only where elision cannot say the truth (clippy's `needless_lifetimes`).

The live argument is how generic a signature should be. C-GENERIC asks functions to minimise their assumptions with generics, and the standard library's file-system and process APIs follow it with `AsRef`. The cost side (monomorphised copies, longer compiles, trait-bound errors, `.into()` that cannot be inferred, a hidden allocation behind `Into<String>`) is real enough that the standard library wraps its own generic bodies in non-generic inner functions, and the Rust Performance Book recommends the same. This course's position is the one stated above: generic parameters at the public edge where callers really arrive with many types, concrete borrowed or owned types everywhere else.

## When to break the rule

- **Taking `String` for a value you only read, because it crosses an `async` or thread boundary.** A spawned task needs `'static` data, so a function that spawns with its argument takes it owned. Ownership is answering "for how long" here.
- **`&mut Vec<T>` or `&mut String`.** When the function pushes, truncates or reserves, the specific type is the demand. `&mut [T]` is only right when the length does not change.
- **Trait methods and callbacks with a fixed shape.** If a trait you implement says `&String`, you write `&String`.
- **A hot function whose callers all hold one type.** A generic parameter there buys nothing; a concrete one compiles once.
- **Returning a clone on purpose.** A snapshot that must not change under the caller (a configuration read while a reload may happen) is owned data by design; say so in the doc comment.

## How it fails in production

**Symptom: an update "does nothing" and no error is logged.** A handler calls `find_user`, changes the result, and the change never appears. Diagnosis: the lookup returns an owned copy (`Option<User>`, `Vec<Order>`), so the caller modified a temporary. The type said so, but only to someone reading it as a promise. Fix: return `Option<&User>` for reads and provide `find_user_mut` (or a method on the owner) for writes; a value that is meant to be a snapshot gets a name that says so.

**Symptom: allocation-heavy CPU profiles in a request path, with `to_string`, `to_lowercase` or `clone` near the top.** Diagnosis: signatures that demand owned or exact types (`String` and `&String` parameters, `&Option<String>`), so every caller converts before it calls, plus functions such as the port's `escape_html` that allocate on paths where nothing changes. A heap profiler attributes the allocations to their call sites. Fix: borrowed parameters, and `Cow` returns where the unchanged case is common; the escaping measurement above went from 3.06 to 0.04 allocations per call.

**Symptom: a dependency bump or a refactor breaks dozens of call sites that only read a field.** Diagnosis: a public getter returns `&Vec<T>` or `&String`, and changing the field's type (to a `VecDeque`, a `Box<str>`, an interned `Arc<str>`) changed the signature. Fix: return `&[T]`, `&str` or `impl Iterator<Item = &T>`, which promise the contents, not the container.

**Symptom: callers clone keys or arguments just to keep a lookup's result.** Diagnosis: a signature ties the output to an input it does not borrow from, usually from accepting the compiler's "consider introducing a named lifetime parameter" suggestion as written. Fix: give the output the lifetime of the inputs it really comes from, and leave the others elided.

## What a reviewer flags

- **`&String`, `&Vec<T>`, `&PathBuf`, `&Box<T>` parameters.** Take `&str`, `&[T]`, `&Path`, `&T`.
- **A borrowed parameter that the body immediately `.clone()`s or `.to_string()`s into storage.** Take it by value.
- **An owned parameter the body only reads.** Borrow it.
- **`&Option<T>`.** `Option<&T>`, and `as_deref()` at the call site.
- **Returning `&String` or `&Vec<T>`.** Return `&str`, `&[T]` or an iterator.
- **Returning owned clones from a lookup.** Return a reference, or name the snapshot.
- **A function that always allocates although its input is usually fine.** `Cow`.
- **Explicit lifetimes that tie the output to more inputs than it borrows from.** Name only the real source.
- **A long body behind `impl AsRef<Path>` or `impl Into<String>`.** Move it into a non-generic inner function.

## Exercises

```exercise
id: say-what-the-result-borrows
title: "Fix it: say what each result borrows from"
prompt: |
  Neither function compiles. `Settings::get_or` returns either a stored value or the caller's
  default, and elision's third rule says its result borrows from `self` only. `normalise_tag`
  returns a reference to a `String` it created, which is dropped when the function returns.

  Fix both signatures so that they say what their results really borrow from. The tests check the
  details: the result of `get_or` must not borrow from the key (a caller may drop the key and keep
  the value), and `normalise_tag` must hand back a borrowed `&str` inside a `Cow` whenever the tag
  needs no change, allocating only when it has to lowercase.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    pub struct Settings {
        values: HashMap<String, String>,
    }

    impl Settings {
        pub fn new(pairs: &[(&str, &str)]) -> Self {
            Settings {
                values: pairs
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            }
        }

        /// The value stored under `key`, or `default` when there is none.
        pub fn get_or(&self, key: &str, default: &str) -> &str {
            match self.values.get(key) {
                Some(value) => value,
                None => default,
            }
        }
    }

    /// Tags are compared trimmed and lowercase. Almost every tag already is, and
    /// those must come back without allocating.
    pub fn normalise_tag(tag: &str) -> &str {
        let trimmed = tag.trim();
        if trimmed.chars().any(char::is_uppercase) {
            let lowered = trimmed.to_lowercase();
            return &lowered;
        }
        trimmed
    }
test_file:
  rust: |
    use exercise::*;
    use std::borrow::Cow;

    fn settings() -> Settings {
        Settings::new(&[("region", "eu-west-1"), ("tier", "gold")])
    }

    #[test]
    fn get_or_returns_the_stored_value() {
        assert_eq!(settings().get_or("region", "us-east-1"), "eu-west-1");
    }

    #[test]
    fn get_or_falls_back_to_the_default() {
        assert_eq!(settings().get_or("zone", "us-east-1a"), "us-east-1a");
    }

    #[test]
    fn the_result_does_not_borrow_the_key() {
        let settings = settings();
        let tier = {
            let key = String::from("tier");
            settings.get_or(&key, "free")
        }; // `key` is gone; the value came from `settings`, so `tier` is still valid
        assert_eq!(tier, "gold");
    }

    #[test]
    fn a_default_can_come_from_a_shorter_lived_string() {
        let fallback = String::from("standard");
        let settings = settings();
        assert_eq!(settings.get_or("plan", &fallback), "standard");
    }

    #[test]
    fn a_clean_tag_is_borrowed_not_copied() {
        let tag = normalise_tag("rust");
        assert!(
            matches!(tag, Cow::Borrowed("rust")),
            "expected Cow::Borrowed(\"rust\"), got {tag:?}"
        );
    }

    #[test]
    fn trimming_alone_still_borrows() {
        let tag = normalise_tag("  async ");
        assert!(
            matches!(tag, Cow::Borrowed("async")),
            "expected Cow::Borrowed(\"async\"), got {tag:?}"
        );
    }

    #[test]
    fn uppercase_letters_are_lowered_into_a_new_string() {
        let tag = normalise_tag(" Tokio ");
        assert!(
            matches!(&tag, Cow::Owned(s) if s == "tokio"),
            "expected Cow::Owned(\"tokio\"), got {tag:?}"
        );
    }
hints:
  - "For `get_or`, list where the returned `&str` can come from: the map inside `self`, or `default`. Give those two inputs, and the output, one named lifetime. Leave `key` elided."
  - "The compiler's suggestion for `get_or` names only `default`; then the arm that returns a stored value fails. The result comes from two places, so both need the lifetime."
  - "`normalise_tag` cannot return `&str` when it had to build a new string. `std::borrow::Cow<'_, str>` holds either `Cow::Borrowed(&str)` or `Cow::Owned(String)`, and `trim` alone only borrows."
time_limit_ms: 3000
```

```exercise
id: signatures-that-borrow
title: "Make it idiomatic: signatures that borrow what they read and own what they keep"
prompt: |
  This user directory works and its tests pass, but every signature demands more than it needs. A
  reviewer asks for:

  - parameters that borrow the least specific type that works: `&str`, `&[T]`, `Option<&str>`,
    never `&String`, `&Vec<_>` or `&Option<_>`;
  - lookups that return references into the directory (`Option<&User>`, `Vec<&User>`,
    `Option<&str>`) instead of copies;
  - `rename` taking ownership of the name it stores;
  - no copying inside the file: no `.clone()`, `.cloned()`, `.to_string()`, `.to_owned()`,
    `.to_vec()`, `.into()`, `String::from` or `format!`, and no helper that takes an owned
    `String` it only reads;
  - no `#[allow]` or `#[expect]` to quiet a lint.

  Keep the public names. Done when the tests pass, clippy is quiet with `needless_pass_by_value`
  and `ref_option` added, and none of the rules above matches.
languages: [rust]
starter:
  rust: |
    #[derive(Debug, Clone, PartialEq)]
    pub struct User {
        pub id: u64,
        pub email: String,
        pub name: String,
        pub nickname: Option<String>,
        pub roles: Vec<String>,
    }

    pub struct Directory {
        users: Vec<User>,
    }

    impl Directory {
        pub fn new(users: Vec<User>) -> Self {
            Directory { users }
        }

        /// Emails match case-insensitively (they are ASCII) and ignoring surrounding spaces.
        pub fn find_by_email(&self, email: &String) -> Option<User> {
            let wanted = normalise(email.clone());
            self.users
                .iter()
                .find(|u| normalise(u.email.clone()) == wanted)
                .cloned()
        }

        pub fn with_role(&self, role: &String) -> Vec<User> {
            self.users
                .iter()
                .filter(|u| has_role(&u.roles, role))
                .cloned()
                .collect()
        }

        /// The nickname if the user has one, otherwise the name.
        pub fn display_name(&self, id: u64) -> Option<String> {
            let user = self.users.iter().find(|u| u.id == id)?;
            Some(label(&user.nickname, &user.name))
        }

        pub fn rename(&mut self, id: u64, name: &str) -> bool {
            match self.users.iter_mut().find(|u| u.id == id) {
                Some(user) => {
                    user.name = name.to_string();
                    true
                }
                None => false,
            }
        }
    }

    fn normalise(email: String) -> String {
        email.trim().to_ascii_lowercase()
    }

    fn has_role(roles: &Vec<String>, role: &String) -> bool {
        roles.contains(role)
    }

    fn label(nickname: &Option<String>, name: &String) -> String {
        match nickname {
            Some(n) => n.clone(),
            None => name.clone(),
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn user(id: u64, email: &str, name: &str, nickname: Option<&str>, roles: &[&str]) -> User {
        User {
            id,
            email: email.to_string(),
            name: name.to_string(),
            nickname: nickname.map(str::to_string),
            roles: roles.iter().map(|r| r.to_string()).collect(),
        }
    }

    fn directory() -> Directory {
        Directory::new(vec![
            user(1, "ana@example.com", "Ana Lopez", None, &["admin", "dev"]),
            user(2, "bo@example.com", "Bo Chen", Some("bo"), &["dev"]),
            user(3, "cy@example.com", "Cy Diaz", None, &[]),
        ])
    }

    #[test]
    fn finds_a_user_by_email_ignoring_case_and_spaces() {
        let email = String::from("  Bo@Example.COM ");
        let found = directory().find_by_email(&email).map(|u| u.id);
        assert_eq!(found, Some(2));
    }

    #[test]
    fn an_unknown_email_finds_nobody() {
        let email = String::from("dee@example.com");
        assert_eq!(directory().find_by_email(&email).map(|u| u.id), None);
    }

    #[test]
    fn lists_users_with_a_role_in_order() {
        let role = String::from("dev");
        let dir = directory();
        let ids: Vec<u64> = dir.with_role(&role).iter().map(|u| u.id).collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn the_display_name_prefers_the_nickname() {
        let dir = directory();
        assert_eq!(dir.display_name(2).as_deref(), Some("bo"));
        assert_eq!(dir.display_name(1).as_deref(), Some("Ana Lopez"));
        assert_eq!(dir.display_name(9).as_deref(), None);
    }

    #[test]
    fn renaming_changes_the_name_and_reports_missing_users() {
        let mut dir = directory();
        assert!(dir.rename(3, "Cy Díaz".into()), "user 3 exists");
        assert_eq!(dir.display_name(3).as_deref(), Some("Cy Díaz"));
        assert!(!dir.rename(9, "Nobody".into()), "user 9 does not exist");
    }
lints: [clippy::needless_pass_by_value, clippy::ref_option]
forbid:
  - pattern: '&\s*(mut\s+)?(String\b|Vec\s*<|Option\s*<)'
    message: "Borrow the least specific type: `&str`, `&[T]`, `Option<&T>`, not `&String`, `&Vec<_>` or `&Option<_>`."
  - pattern: '\.(clone|cloned|to_string|to_owned|to_vec|into)\(\)|String::from|format!'
    message: "Lend out what the directory holds and take ownership of what it keeps: no copies inside the file."
  - pattern: '#\s*!?\[\s*(allow|expect)\s*\('
    message: "Fix the signature instead of silencing the lint."
hints:
  - "Start with the private helpers: `has_role(roles: &[String], role: &str)` (`roles.contains(role)` no longer type-checks; `iter().any(|r| r == role)` does), and compare emails with `trim` and `eq_ignore_ascii_case` instead of building lowercase copies."
  - "`label` returns one of its two inputs, so it needs a named lifetime on both and on the result. Call it with `user.nickname.as_deref()`."
  - "The tests call `display_name(..).as_deref()` and `rename(.., \"...\".into())`, which work with both the old and the new signatures."
time_limit_ms: 3000
```

## Senior signals

- You design a parameter by asking what the function needs to do with it (read, change in place, grow, keep) and take the least specific type that allows exactly that.
- You can explain deref coercion as the reason `&str` and `&[T]` parameters cost callers nothing, and why `&String` excludes callers for no gain.
- You take ownership when the function keeps, sends, transforms or consumes the value, citing C-CALLER-CONTROL, and you borrow otherwise.
- You know what `impl AsRef<Path>` and `impl Into<String>` cost (a body per caller type, inference that stops at `.into()`, a hidden copy) and use the inner-function pattern from `std::fs::read`.
- You reach for `Cow` when the unchanged case is common, and can quote what it saved (here 3.06 to 0.04 allocations per call).
- You read a signature's lifetimes as a statement of what the result borrows from, and you name only the inputs it really comes from.

## Check yourself

```quiz
- q: |-
    Does this compile, and if not, why not?

    ```rust
    pub fn initials(name: &str) -> String {
        name.split_whitespace().filter_map(|w| w.chars().next()).collect()
    }

    fn main() {
        let owned = String::from("Ada Lovelace");
        let boxed: Box<str> = "Grace Hopper".into();
        println!("{} {} {}", initials(&owned), initials(&boxed), initials("Alan Turing"));
    }
    ```
  options: ["It compiles, but each call copies the text into a new `str`", "It fails: `&Box<str>` cannot coerce, only `&String` can", "It fails: a `&String` argument needs `.as_str()` to become `&str`", "It compiles: each argument coerces to `&str` through `Deref`"]
  answer: 3
  explanation: >-
    Deref coercion turns `&T` into `&U` when `T: Deref<Target = U>`. `String` and `Box<str>` both deref to `str`, so `&owned` and `&boxed` become `&str` at the call, and a literal already is one. No bytes are copied: the coercion reads the pointer and length out of the owner. That is why `&str` is the parameter type to choose; `&String` would reject the box and the literal.
- q: |-
    Which signature should this function have?

    ```rust
    pub struct Order {
        pub id: u64,
        pub notes: Vec<String>,
    }

    pub fn add_note(order: &mut Order, note: &str) {
        order.notes.push(note.to_string());
    }
    ```
  options: ["`note: &String`, so callers holding a `String` avoid a copy", "`note: impl AsRef<str>`, so it accepts both text types", "`note: String`, because the order keeps the note", "Keep it: `&str` is always the most flexible text parameter"]
  answer: 2
  explanation: >-
    The note is stored, so the function needs ownership, and C-CALLER-CONTROL says to take it by value rather than borrow and copy. A caller with a `String` it no longer needs then moves it in for free, and a caller that wants to keep its copy clones it visibly. `&str` is right for text that is only read; `&String` is strictly worse than `&str`; `AsRef<str>` still borrows, so the copy would remain.
- q: |-
    What happens when you compile this?

    ```rust fails
    pub struct Config {
        pub name: String,
    }

    impl Config {
        pub fn name_or<'a>(&'a self, fallback: &'a str) -> &'a str {
            if self.name.is_empty() { fallback } else { &self.name }
        }
    }

    fn main() {
        let config = Config { name: String::new() };
        let shown = {
            let fallback = String::from("anonymous");
            config.name_or(&fallback)
        };
        println!("{shown}");
    }
    ```
  options: ["It compiles, but reading `shown` is undefined behaviour", "It fails: the method's lifetimes need a `where 'a: 'b` clause", "It prints `anonymous`, because `shown` keeps the string alive", "It fails: `fallback` does not live long enough for `shown`"]
  answer: 3
  explanation: >-
    The signature promises that the result may borrow from `fallback`, and here it really does. `fallback` is dropped at the end of the inner block while `shown` still uses it, so the borrow checker reports E0597. A reference never keeps its referent alive, and safe Rust has no undefined behaviour to fall into: the compiler refuses instead. Keeping `fallback` in the outer scope fixes it.
- q: >-
    A public function `pub fn summary(path: impl AsRef<Path>) -> Result<Summary, Error>` has an 80-line body, and the crate calls it with `&str`, `String`, `&Path` and `PathBuf`. What does a reviewer suggest, and why?
  options: ["Move the body into a non-generic inner `fn` taking `&Path`", "Mark it `#[inline]`, so each caller gets a specialised copy", "Box the body in a closure, so the compiler shares it between types", "Change it to `path: &PathBuf`, so there is one concrete type"]
  answer: 0
  explanation: >-
    A generic function is compiled once per concrete argument type, so the 80-line body is duplicated up to four times. Converting with `as_ref()` in a one-line generic shim and calling a non-generic inner function keeps the convenient signature with one copy of the body, which is how `std::fs::read` is written. `&PathBuf` would reject `&str` and `&Path` callers; `#[inline]` adds copies rather than removing them.
- q: >-
    `escape_html` returns `Cow<'_, str>`. On a workload where 1 name in 50 needs escaping, it measured 0.04 allocations and about 20 ns per call, against 1.02 allocations and about 60 ns for the best version returning `String`. What does the `Cow` version do differently?
  options: ["It escapes in place inside the caller's string buffer", "It caches each escaped result, so repeated names allocate once", "It returns the input borrowed when it contains nothing to escape", "It returns a `&'static str` for the common names it recognises"]
  answer: 2
  explanation: >-
    A scan finds no `&`, `<` or `>` in 49 names out of 50, and those come back as `Cow::Borrowed(text)`: no allocation, no copy. Only the fiftieth builds a new `String`. A `&str` parameter cannot be modified in place, and nothing is cached. When every name needs escaping the two versions cost the same, so `Cow` pays off exactly when the unchanged case is common.
```
