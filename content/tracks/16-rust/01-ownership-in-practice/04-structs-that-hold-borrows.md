---
slug: structs-that-hold-borrows
title: "Structs that hold borrows: owned models, borrowed views and the self-referential trap"
description: Decide whether a struct owns its data or borrows it, read what a lifetime parameter promises, recognise the self-referential struct and the four ways out (ranges, owner and view, index arenas, a crate), and model trees with parent links as indices, with the index-against-Rc cost measured.
minutes: 60
difficulty: hard
tags: [rust, lifetimes, ownership, borrowing, serde, arenas, self-referential, languages]
---
A content service loads every lesson file once at start-up and serves them for the life of the process. In Python the model is a dataclass and nobody thinks about where its strings live:

```python
from dataclasses import dataclass
from pathlib import Path


@dataclass
class Lesson:
    slug: str
    body: str
    headings: list[str]


def parse(source: str) -> Lesson | None:
    if not source.startswith("---\n") or "\n---\n" not in source:
        return None
    front, body = source[4:].split("\n---\n", 1)
    slugs = [line[6:] for line in front.splitlines() if line.startswith("slug: ")]
    headings = [line[3:] for line in body.splitlines() if line.startswith("## ")]
    return Lesson(slugs[0], body, headings) if slugs else None


def load(directory: Path) -> list[Lesson]:
    return [lesson for p in directory.iterdir() if (lesson := parse(p.read_text()))]
```

Every slice in that code is a copy: CPython builds a new string object for `source[4:]`, for each `line[3:]` and for each element `split` returns. The garbage collector decides when they die. The engineer porting it has just learned that a Rust `&str` slice costs nothing, writes `body: &str` in the struct, gets `error[E0106]: missing lifetime specifier`, and accepts the compiler's suggestion to add `<'a>`. The result compiles and its unit tests pass:

```rust
/// A lesson file: front matter between `---` lines, then Markdown.
pub struct Lesson<'a> {
    pub slug: &'a str,
    pub body: &'a str,
    pub headings: Vec<&'a str>,
}

impl<'a> Lesson<'a> {
    pub fn parse(source: &'a str) -> Option<Lesson<'a>> {
        let (front, body) = source.strip_prefix("---\n")?.split_once("\n---\n")?;
        let slug = front.lines().find_map(|l| l.strip_prefix("slug: "))?;
        let headings = body.lines().filter_map(|l| l.strip_prefix("## ")).collect();
        Some(Lesson { slug, body, headings })
    }
}
```

Then they write the loader, and it does not compile:

```rust fails
pub struct Curriculum<'a> {
    pub lessons: Vec<Lesson<'a>>,
}

pub fn load(dir: &Path) -> io::Result<Curriculum<'_>> {
    let mut lessons = Vec::new();
    for entry in fs::read_dir(dir)? {
        let source = fs::read_to_string(entry?.path())?;
        if let Some(lesson) = Lesson::parse(&source) {
            lessons.push(lesson);
        }
    }
    Ok(Curriculum { lessons })
}
```

```text
error[E0515]: cannot return value referencing local variable `source`
  --> examples/habit.rs:32:5
   |
28 |         if let Some(lesson) = Lesson::parse(&source) {
   |                                             ------- `source` is borrowed here
...
32 |     Ok(Curriculum { lessons })
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^ returns a value referencing data owned by the current function
```

The usual next move is to read every file into a `Vec<String>` in `main`, keep it there, and build the `Curriculum<'_>` from it. That compiles too. A reviewer leaves four comments on the pull request.

1. **A lesson lives as long as the process, so it should own its text.** `Lesson<'a>` says "I am valid only while somebody else keeps the source alive". Nothing in the design wants that: the sources have no other use, and the struct is a long-lived data model, not a view.
2. **The lifetime will spread.** `Curriculum<'a>` holds lessons, so it gets the parameter. So does the application state that holds the curriculum, and every handler that names that state. The first time anything needs `'static` (a spawned task, a router's state), the whole chain fails at once.
3. **`load` cannot return what it parsed.** The parsed lessons and the text they borrow want to live in the same place, which is the one struct Rust will not let you write directly (the self-referential struct, below). Hoisting the `Vec<String>` into `main` moves the problem; it does not solve it.
4. **The borrowing parse step is fine.** A view that lives for the duration of `parse` is exactly where a borrow belongs. The decision is where to stop borrowing.

## The idiom: own in the model, borrow in the view

```rust
use std::path::Path;
use std::{fs, io};

/// A lesson as the server keeps it: loaded once, read for the life of the process.
pub struct Lesson {
    pub slug: String,
    pub body: String,
    pub headings: Vec<String>,
}

impl Lesson {
    pub fn parse(source: &str) -> Option<Lesson> {
        let (front, body) = source.strip_prefix("---\n")?.split_once("\n---\n")?;
        let slug = front.lines().find_map(|l| l.strip_prefix("slug: "))?;
        let headings = body.lines().filter_map(|l| l.strip_prefix("## "));
        Some(Lesson {
            slug: slug.to_string(),
            body: body.to_string(),
            headings: headings.map(String::from).collect(),
        })
    }
}

pub struct Curriculum {
    pub lessons: Vec<Lesson>,
}

pub fn load(dir: &Path) -> io::Result<Curriculum> {
    let mut lessons = Vec::new();
    for entry in fs::read_dir(dir)? {
        let source = fs::read_to_string(entry?.path())?;
        if let Some(lesson) = Lesson::parse(&source) {
            lessons.push(lesson);
        }
    }
    Ok(Curriculum { lessons })
}
```

The parse still borrows while it works: `front`, `body`, `slug` and each heading are `&str` slices of `source`, and nothing is copied until the struct is built. The copy happens once per field, at the boundary between a short-lived view and long-lived state, and after it `source` can be dropped at the end of each loop iteration. `Curriculum` has no lifetime parameter, so it is `Send + Sync + 'static` and can be shared across a server's threads. That is what this app does: `Lesson` in `crates/core/src/content/model.rs` owns every field (`body: String`, `toc: Vec<Heading>`), and `AppState` in `crates/api/src/state.rs` holds the whole curriculum as `Arc<Curriculum>`.

The copies cost a few allocations per lesson, paid once at boot. If a copy ever matters (a 2 GB file, millions of records), you still do not borrow: you keep the source and store positions into it, as the section on self-referential structs shows.

## What a lifetime parameter on a struct promises

A struct with a lifetime parameter is a borrow with named fields. The Rust Programming Language puts it in "In Struct Definitions" (chapter 10.3): an instance of such a struct cannot outlive the reference it holds. Every borrowing type has the same shape:

```rust
pub struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    pub fn new(input: &'a str) -> Parser<'a> {
        Parser { input, pos: 0 }
    }

    /// The next whitespace-separated word, borrowed from the input.
    pub fn next_word(&mut self) -> Option<&'a str> {
        let rest = self.input[self.pos..].trim_start();
        let start = self.input.len() - rest.len();
        let len = rest.find(char::is_whitespace).unwrap_or(rest.len());
        self.pos = start + len;
        (len > 0).then(|| &self.input[start..start + len])
    }
}

fn main() {
    let request = String::from("GET /orders HTTP/1.1");
    let mut parser = Parser::new(&request);
    let method = parser.next_word();
    let path = parser.next_word();
    println!("{method:?} {path:?}");
}
```

```text
Some("GET") Some("/orders")
```

The `'a` in `next_word`'s return type is the interesting one. It says the word borrows from the *input*, not from the parser, so `method` stays valid while `parser` is borrowed mutably a second time. Write the return type as `Option<&str>` instead, and elision ties the result to `&mut self`, the only reference parameter. The same `main` then fails, because `method` now keeps the parser itself mutably borrowed:

```rust fails
    pub fn next_word(&mut self) -> Option<&str> {
```

```text
error[E0499]: cannot borrow `parser` as mutable more than once at a time
  --> examples/parser_elided.rs:25:16
   |
24 |     let method = parser.next_word();
   |                  ------ first mutable borrow occurs here
25 |     let path = parser.next_word();
   |                ^^^^^^ second mutable borrow occurs here
26 |     println!("{method:?} {path:?}");
   |                ------ first borrow later used here
```

Lifetimes are erased before code generation, so both versions of `next_word` compile to the same machine code. That is the first thing to internalise about annotations: **they name relationships, they do not extend anything.** No annotation makes a value live longer. `'a` is a name for "however long the input is borrowed", chosen by the caller at each use, and the annotations let the compiler check each function from its signature alone. Adding `'a` to silence an error only ever works when the relationship you wrote down was already true.

The second thing is that the struct cannot outlive its source, which is the whole promise. A function that reads a file and hands back a parser over it breaks the promise:

```rust fails
pub fn open(path: &str) -> std::io::Result<Parser<'_>> {
    let text = std::fs::read_to_string(path)?;
    Ok(Parser::new(&text))
}
```

```text
error[E0515]: cannot return value referencing local variable `text`
  --> examples/parser.rs:23:5
   |
23 |     Ok(Parser::new(&text))
   |     ^^^^^^^^^^^^^^^-----^^
   |     |              |
   |     |              `text` is borrowed here
   |     returns a value referencing data owned by the current function
```

Trace it the way the checker does. The signature, through elision, says the returned parser borrows from `path`, the only reference parameter. The body builds one that borrows from `text`, a `String` owned by `open` and freed at its closing brace. A `Parser` pointing at it would dangle, so it is rejected. The fix is a change of ownership, not of annotation: return the `String` and let the caller create the parser over a buffer it keeps.

Since Rust 1.89 the compiler also warns, through the `mismatched_lifetime_syntaxes` lint, when a signature such as `fn parse(raw: &str) -> Request` hides a struct's lifetime, and suggests `Request<'_>`. Take the suggestion: `'_` in a signature is how a reader sees at a glance that the result is a view of an argument.

[Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) separates the two meanings of `'static`. The one that matters for structs is the bound. `T: 'static` means "`T` owns everything it needs or borrows only from the binary". It does not mean "lives forever". A `String` satisfies it and is freed the moment its owner goes out of scope; a `Request<'static>` built from string literals satisfies it too, because literals are part of the program. A `Request<'_>` borrowed from a buffer read off a socket never does.

## Where a borrowing struct is right

The standard library is the best precedent, and it is consistent. Every borrowing type it exports is a short-lived view, created by a method on the owner and dropped before the owner changes: `std::str::Split<'a, P>` and `Chars<'a>` over a string, `std::slice::Iter<'a, T>` over a slice, `std::collections::hash_map::Iter<'a, K, V>`, `std::path::Components<'a>`, and guards such as `std::cell::Ref<'b, T>` and `std::sync::MutexGuard<'a, T>`. None of them is meant to be stored in a long-lived struct. Your own borrowing structs belong to the same families:

- **Parsers and tokenisers** that walk an input and hand out slices of it.
- **Iterators** over your own collections.
- **Views and guards** that give structured access to part of something for the length of an operation: a `Page<'a>` over a slice of results, a `Transaction<'a>` borrowing a connection.
- **Zero-copy deserialisation**, where a parsed message points into the buffer it was read from.

The last one is where the borrow buys measurable speed, and where it has a trap. serde implements `Deserialize<'de>` for `&'de str`, so a struct with `&'a str` fields deserialises without allocating, borrowing each string from the JSON buffer:

```rust
use serde::Deserialize;
use std::borrow::Cow;

#[derive(Debug, Deserialize)]
pub struct Event<'a> {
    kind: &'a str,
    #[serde(borrow)]
    message: Cow<'a, str>,
}

fn main() {
    let body = r#"{"kind": "login", "message": "ok from \"10.0.0.7\""}"#;
    let event: Event = serde_json::from_str(body).unwrap();
    let borrowed = matches!(event.message, Cow::Borrowed(_));
    println!("{} borrowed={borrowed}: {}", event.kind, event.message);

    let plain = r#"{"kind": "login", "message": "ok"}"#;
    let event: Event = serde_json::from_str(plain).unwrap();
    println!("borrowed={}", matches!(event.message, Cow::Borrowed(_)));

    let escaped = r#"{"kind": "log\"in", "message": "ok"}"#;
    println!("{:?}", serde_json::from_str::<Event>(escaped).map(|e| e.kind.len()));
}
```

```text
login borrowed=false: ok from "10.0.0.7"
borrowed=true
Err(Error("invalid type: string \"log\\\"in\", expected a borrowed string", line: 1, column: 18))
```

Three behaviours, each a consequence of the mechanism. A borrowed `&str` must be a contiguous slice of the input, and a JSON string with an escape (`\"`, `\n`, `\u00e9`) is not, because its decoded text exists nowhere in the buffer. So `&'a str` fails *at run time* on any escaped string. `Cow<'a, str>` with `#[serde(borrow)]` borrows when it can and allocates when it must: the first message had escapes and came back owned, the second borrowed. Without the `#[serde(borrow)]` attribute, a `Cow` field is always owned (checked here with serde 1.0.230 and serde_json 1.0.157), which surprises people who added the `Cow` precisely to borrow. And borrowing needs a buffer that outlives the value: `serde_json::from_reader` requires `DeserializeOwned`, so a borrowing struct can only come from `from_str` or `from_slice` over bytes you keep. The services module returns to borrowed deserialisation in its serde lesson.

What it buys, measured with `rustc 1.98.1 -O` on a Ryzen 9 9950X3D under WSL2: deserialising 100,000 JSON records with four string fields took 106 to 111 ns per record into `String` fields and 75 to 80 ns into `&str` fields, over five rounds. About 30% faster, four allocations fewer per record. Real, and worth having on a hot ingestion path; not an order of magnitude, because most of the time goes on parsing, not allocating.

## Where a borrowing struct is a trap

The trap is a borrowing struct in anything that outlives the operation that created it: stored in a cache, kept in application state, sent to another task or thread. All three hit the same wall, the `'static` bound, and the compiler reports it at the point of use, often far from the struct. A request view handed to a background task:

```rust fails
#[derive(Debug)]
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
}

pub fn parse(raw: &str) -> Option<Request<'_>> {
    let mut parts = raw.split(' ');
    Some(Request {
        method: parts.next()?,
        path: parts.next()?,
    })
}

async fn audit(req: Request<'_>) {
    println!("{} {}", req.method, req.path);
}

pub async fn handle(raw: String) {
    let Some(req) = parse(&raw) else { return };
    tokio::spawn(audit(req));
}
```

```text
error[E0597]: `raw` does not live long enough
   --> examples/spawn_view.rs:20:27
    |
 19 | pub async fn handle(raw: String) {
    |                     --- binding `raw` declared here
 20 |     let Some(req) = parse(&raw) else { return };
    |                           ^^^^ borrowed value does not live long enough
 21 |     tokio::spawn(audit(req));
    |     ------------------------ argument requires that `raw` is borrowed for `'static`
 22 | }
    | - `raw` dropped here while still borrowed
    |
note: requirement that the value outlives `'static` introduced here
   --> /home/tristan/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/tokio-1.54.2/src/task/spawn.rs:176:28
    |
176 |         F: Future + Send + 'static,
    |                            ^^^^^^^
```

The spawned task may run after `handle` returns, so it may not hold anything `handle` owns. The fix is to move ownership into the task (`audit` takes an owned struct, or the task takes `raw` and parses inside), not to annotate. The Rust Programming Language's section "The Static Lifetime" warns about exactly the tempting wrong fix: when an error suggests `'static`, the problem is usually a dangling reference or a lifetime mismatch, and you fix that instead of writing `'static`.

The second cost is contagion. A lifetime parameter is part of the type, so every type that contains a borrowing struct must declare one too: `Curriculum<'a>`, then `AppState<'a>`, then `Box<dyn Handler + 'a>`, then the generic bounds of every function that takes them. A team that puts `'a` on a core model finds out when the first refactor touches forty files, and again when an `async` function that holds one must be spawned.

### The rule of thumb, and where it is written down

The community's short form is: **own in long-lived data models, borrow in function signatures and short-lived views.** No single canonical document states it in those words. Its parts are written down in three places:

- The Rust Programming Language, "Ownership of Struct Data" (chapter 5.1), explains that its `User` struct holds `String` rather than `&str` as a deliberate choice, so that each instance owns all of its data and that data is valid for as long as the struct is.
- The Rust API Guidelines' C-CALLER-CONTROL covers the signature half: a function that does not need ownership of an argument should borrow it, and one that does need it should take it by value rather than borrow and clone. The [lesson on signatures](/learn/rust/ownership-in-practice/borrowing-in-signatures) works through it.
- The standard library's own types, listed above: every borrowing struct it exports is a view or a guard.

This course states the rule as a test you can apply in review: **if the value must survive the statement, the request or the loop iteration that produced its source, it owns.** Everything else may borrow, and should when the copy would cost something.

## Two lifetime parameters, and when you need them

Almost never. One parameter is right whenever every borrow in the struct comes from the same place, which covers nearly every view. The exception is a struct that holds a *mutable* borrow of something that itself holds borrows. A collector that writes words into a caller's buffer:

```rust fails
/// Collects the words of each line it is given into a caller's buffer.
pub struct Collector<'a> {
    out: &'a mut Vec<&'a str>,
}

impl<'a> Collector<'a> {
    pub fn feed(&mut self, line: &'a str) {
        self.out.extend(line.split_whitespace());
    }
}

fn main() {
    let text = String::from("GET /orders\nPOST /orders");
    let mut words = Vec::new();
    {
        let mut c = Collector { out: &mut words };
        for line in text.lines() {
            c.feed(line);
        }
    }
    println!("{words:?}");
}
```

```text
error[E0502]: cannot borrow `words` as immutable because it is also borrowed as mutable
  --> examples/two_lt.rs:21:16
   |
16 |         let mut c = Collector { out: &mut words };
   |                                      ---------- mutable borrow occurs here
...
21 |     println!("{words:?}");
   |                ^^^^^
   |                |
   |                immutable borrow occurs here
   |                mutable borrow later used here
```

The collector is long gone by line 21, yet the mutable borrow is "later used here". The mechanism is variance. `&'a mut T` is *invariant* in `T`: the compiler may not shrink the `'a` inside `Vec<&'a str>`, because the vector could otherwise be filled with shorter borrows. With one name for both, the exclusive borrow of `words` must last as long as the strings inside it, which is until `words` is last used, including the `println!`. Two names let the exclusive borrow end when the collector does while the words keep their own, longer lifetime:

```rust
/// Collects the words of each line it is given into a caller's buffer.
pub struct Collector<'buf, 'src> {
    out: &'buf mut Vec<&'src str>,
}

impl<'src> Collector<'_, 'src> {
    pub fn feed(&mut self, line: &'src str) {
        self.out.extend(line.split_whitespace());
    }
}

fn main() {
    let text = String::from("GET /orders\nPOST /orders");
    let mut words = Vec::new();
    {
        let mut c = Collector { out: &mut words };
        for line in text.lines() {
            c.feed(line);
        }
    }
    println!("{words:?}");
}
```

```text
["GET", "/orders", "POST", "/orders"]
```

The pattern to recognise in review is `&'a mut Something<'a>`: the same name on a mutable borrow and on what it points to. It is almost always a bug waiting for its first caller, and the fix is a second parameter.

## The self-referential struct

The opening's third review comment pointed here. The natural owner of a lesson's source is the lesson, so the next attempt keeps both in one struct:

```rust fails
pub struct Lesson<'a> {
    source: String,
    headings: Vec<&'a str>,
}

impl<'a> Lesson<'a> {
    pub fn parse(source: String) -> Lesson<'a> {
        let headings = source.lines().filter_map(|l| l.strip_prefix("## ")).collect();
        Lesson { source, headings }
    }
}
```

```text
error[E0515]: cannot return value referencing function parameter `source`
 --> examples/selfref.rs:9:9
  |
8 |         let headings = source.lines().filter_map(|l| l.strip_prefix("## ")).collect();
  |                        ------ `source` is borrowed here
9 |         Lesson { source, headings }
  |         ^^^^^^^^^^^^^^^^^^^^^^^^^^^ returns a value referencing data owned by the current function

error[E0505]: cannot move out of `source` because it is borrowed
 --> examples/selfref.rs:9:18
  |
6 | impl<'a> Lesson<'a> {
  |      -- lifetime `'a` defined here
7 |     pub fn parse(source: String) -> Lesson<'a> {
  |                  ------ binding `source` declared here
8 |         let headings = source.lines().filter_map(|l| l.strip_prefix("## ")).collect();
  |                        ------ borrow of `source` occurs here
9 |         Lesson { source, headings }
  |         ---------^^^^^^------------
  |         |        |
  |         |        move out of `source` occurs here
  |         returning this value requires that `source` is borrowed for `'a`
```

It cannot be written, for three reasons that stack.

1. **There is no name for "my own field".** `'a` is a parameter: whoever uses `Lesson<'a>` picks it, and it must refer to something outside the value. Safe Rust has no lifetime meaning "as long as the `source` next to me".
2. **Moves are copies of the bytes.** Moving a `Lesson` into a `Vec`, or returning it, copies its fields to a new address. The `String`'s heap buffer happens not to move, but the borrow checker reasons about the variable `source`, not about where its bytes happen to live, and E0505 is it refusing to move a value that is borrowed. A struct holding a `[u8; 64]` and a slice of it would dangle for real after a move.
3. **Mutation would dangle even without a move.** Any `&mut self` method could call `self.source.push_str(..)`, which may reallocate the buffer and leave every heading pointing at freed memory.

Rust's whole memory model assumes any value can be moved by copying its bytes, which is why a value must never point into itself. The one place the language needs self-reference, futures generated from `async` code, is why `Pin` exists, as Rust essentials explains. Your structs do not get that machinery for free, and you do not need it. There are four ways out, in the order to try them.

### 1. Store positions instead of references

Keep the owner, and record *where* the interesting parts are rather than pointing at them:

```rust
use std::range::Range; // the Copy range type that `substr_range` returns

/// Owns its source and remembers where the interesting parts are.
pub struct Lesson {
    source: String,
    slug: Range<usize>,
    headings: Vec<Range<usize>>,
}

impl Lesson {
    pub fn parse(source: String) -> Option<Lesson> {
        // Borrow to find the parts, then keep only their positions.
        let (front, body) = source.strip_prefix("---\n")?.split_once("\n---\n")?;
        let slug = front.lines().find_map(|l| l.strip_prefix("slug: "))?;
        let slug = source.substr_range(slug)?;
        let headings = body
            .lines()
            .filter_map(|l| l.strip_prefix("## "))
            .filter_map(|h| source.substr_range(h))
            .collect();
        Some(Lesson { source, slug, headings })
    }

    pub fn slug(&self) -> &str {
        &self.source[self.slug]
    }

    pub fn headings(&self) -> impl Iterator<Item = &str> {
        self.headings.iter().map(|r| &self.source[*r])
    }
}

fn main() {
    let source = "---\nslug: borrowing\n---\n## Signatures\nText.\n## Lifetimes\n".to_string();
    let lesson = Lesson::parse(source).expect("a well-formed lesson");
    // Lesson owns its data, so it can move to another thread and back.
    let lesson = std::thread::spawn(move || lesson).join().unwrap();
    println!("{}: {:?}", lesson.slug(), lesson.headings().collect::<Vec<_>>());
}
```

```text
borrowing: ["Signatures", "Lifetimes"]
```

The parse borrows, exactly as before; the borrows end before `source` moves into the struct, so the checker is satisfied. The accessors rebuild a `&str` on demand, tied by elision to `&self`, and the bounds check on each slice is the only run-time cost. Two recent additions make this pleasant: `str::substr_range` (stable since Rust 1.98) turns a subslice back into its byte range, and it returns `std::range::Range` (stable since 1.96), which unlike the older `std::ops::Range` is `Copy`, so the accessors need no `.clone()`. On an older toolchain, compute the offsets with `find`, or by subtracting the two slices' `as_ptr()` addresses.

Positions survive moves, clones and serialisation, because they mean the same thing wherever the buffer is. They do not survive mutation of the buffer, which is why the struct keeps `source` private.

### 2. Split the owner from the view

When you do not want to precompute positions, make the owner and the view two types: `LessonSource(String)` owns, and `fn view(&self) -> LessonView<'_>` parses on demand and returns a borrowing view. The owner goes into long-lived state; views are created inside handlers and dropped at the end. This is what the standard library does with `String` and `Chars<'_>`, and what most parsers that support zero-copy do. Reparsing costs something each time, so this split suits cheap views or rare access.

### 3. Graph- and tree-shaped data: an arena of indices

A Python comment thread is a graph of objects pointing at each other:

```python
class Comment:
    def __init__(self, author, text, parent=None):
        self.author, self.text = author, text
        self.parent, self.replies = parent, []
        if parent:
            parent.replies.append(self)
```

Transliterated, `parent: Option<&Comment>` hits the self-referential wall from another side: a reply borrows its parent, and the parent must be mutated to record the reply, while it is borrowed. The idiomatic shape puts every node in one `Vec` owned by the container, and turns every link into an index wrapped in a type:

```rust
/// A handle to a comment: an index into `Thread::comments`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommentId(u32);

pub struct Comment {
    pub author: String,
    pub text: String,
    parent: Option<CommentId>,
    replies: Vec<CommentId>,
}

/// Owns every comment; links between them are ids, not references.
#[derive(Default)]
pub struct Thread {
    comments: Vec<Comment>,
}

impl Thread {
    pub fn post(&mut self, parent: Option<CommentId>, author: &str, text: &str) -> CommentId {
        let id = CommentId(self.comments.len() as u32);
        self.comments.push(Comment {
            author: author.to_string(),
            text: text.to_string(),
            parent,
            replies: Vec::new(),
        });
        if let Some(p) = parent {
            self.comments[p.0 as usize].replies.push(id);
        }
        id
    }

    pub fn get(&self, id: CommentId) -> &Comment {
        &self.comments[id.0 as usize]
    }

    /// The comment, its parent, its parent's parent, up to the top level.
    pub fn ancestors(&self, id: CommentId) -> impl Iterator<Item = &Comment> {
        std::iter::successors(Some(self.get(id)), |c| c.parent.map(|p| self.get(p)))
    }

    pub fn replies(&self, id: CommentId) -> impl Iterator<Item = &Comment> {
        self.get(id).replies.iter().map(|&r| self.get(r))
    }
}

fn main() {
    let mut thread = Thread::default();
    let top = thread.post(None, "ana", "Why does this not compile?");
    let answer = thread.post(Some(top), "bo", "The child borrows the parent.");
    let thanks = thread.post(Some(answer), "ana", "Indices it is.");
    thread.post(Some(top), "cy", "Same question here.");

    let chain: Vec<&str> = thread.ancestors(thanks).map(|c| c.author.as_str()).collect();
    println!("{chain:?}");
    println!("{}", thread.replies(top).count());
}
```

```text
["ana", "bo", "ana"]
2
```

Trace `post(Some(answer), "ana", …)` on the thread after the first two posts. `comments` holds `[ana@0, bo@1]`, and `bo@1.parent` is `Some(CommentId(0))`. The new id is `CommentId(2)`, the current length. The push appends `ana@2` with `parent: Some(CommentId(1))`; then `self.comments[1].replies` becomes `[CommentId(2)]`. At no point does one comment borrow another, so `&mut self` is free to mutate any of them, and the whole `Thread` owns its data: it can be stored, sent to a thread and serialised.

The `CommentId` newtype matters more than it looks. A bare `usize` can be confused with any other `usize` (a reply count, an index into a different arena); a newtype with a private field can only come from `post`. What it cannot prevent is using an id from one `Thread` in another, or an id that outlived its comment, both discussed below.

This pattern is what people mean by an *arena* in Rust code review: one owner for all the nodes, links as indices.

### 4. A crate that encapsulates the self-reference

`ouroboros`, `self_cell` and `yoke` let you write the struct the compiler refused, with `unsafe` inside the crate and a safe interface outside. `self_cell` (1.3) is a small declarative macro with no dependencies whose documentation describes it as Miri-tested and contrasts it with `ouroboros` (0.18), a procedural macro that is expensive to compile. `ouroboros` had a soundness advisory in 2023 (RUSTSEC-2023-0042), fixed in 0.16, which is a fair summary of how hard this is to get right. `yoke` (0.8), from the ICU4X internationalisation project, attaches zero-copy deserialised data to the buffer it borrows from (its "cart"), so the pair can be moved and cached together.

They earn their place when the borrowed form is the expensive part to rebuild and positions cannot express it: a parsed syntax tree over a large source, deserialised data that must stay zero-copy while it is cached. Usually you do not need them. Ranges, an owner and view split, or plain owned fields cover the great majority of cases with no `unsafe` anywhere in the dependency graph.

## Trees with parent pointers, measured

A tree with parent links is the canonical shock for a Python engineer: in Python it is three lines, and in Rust the reference version cannot be written. There are two idiomatic answers. One is the index arena above. The other is shared ownership, `Rc<RefCell<Node>>` for children with `Weak` back-pointers to the parent so that the cycle does not leak, which the [next lesson](/learn/rust/ownership-in-practice/shared-ownership-and-interior-mutability) builds and takes apart. Here is what the choice costs, measured with `rustc 1.98.1 -O` on a Ryzen 9 9950X3D under WSL2, best of seven rounds, repeated three times (ranges are across the three runs). Each tree gives node *i* a pseudo-random earlier parent; "walk" goes from every node up to the root:

| | Index arena, 1,000 nodes | `Rc`/`Weak`, 1,000 nodes | Index arena, 100,000 nodes | `Rc`/`Weak`, 100,000 nodes |
|---|---|---|---|---|
| Build, per node | 13–15 ns | 32–36 ns | 22–24 ns | 58–60 ns |
| Walk, per parent step | 1.9–2.0 ns | 1.0 ns | 2.2–2.3 ns | 3.5–3.8 ns |
| Drop, per node | 3.8–3.9 ns | 6.6–7.0 ns | 8.1–8.2 ns | 33–35 ns |
| Allocations | 529 | 1,529 | 53,399 | 153,399 |

Each arena node is 32 bytes inside one `Vec`. Each `Rc` node is a separate allocation of 56 bytes (two 8-byte counts, the `RefCell` flag, the `Weak` parent and the children `Vec`), before the allocator's own overhead. The `Rc` tree pays for one extra allocation per node when it is built and one free per node when it is dropped, which is where its 2.5× build and 4× drop costs at 100,000 nodes come from.

The walk row is the honest one: at 1,000 nodes, everything fits in the L1 cache and the pointer chase was *faster* than indexing, which pays for a bounds check and an address computation per step. At 100,000 nodes the arena's compact layout wins. So the arena's case is not raw traversal speed. It is fewer allocations, cheaper teardown, a value that is trivially `Send`, `Clone` and serialisable, and no `RefCell` borrow panics to design around. Take `Rc` when parts of the graph are owned by different components that come and go independently, which is the next lesson's subject.

Indices have a cost of their own: removal. Delete a node with `swap_remove` and the last node moves into its slot, so every id that pointed at the last node now points at the wrong one, and an id that pointed at the removed node silently finds a stranger. This is the use-after-free bug reborn as a logic bug: memory-safe, and wrong. Catherine West's (kyren) ["My RustConf 2018 Closing Keynote"](https://kyren.github.io/2018/09/14/rustconf-talk.html) (2018) makes the case for indices in large Rust programs and for *generational* indices as the fix: each slot carries a generation counter, a key records the generation it was issued with, and a lookup with a stale key finds a mismatch and returns nothing. `slotmap` is the standard implementation; its documentation states that a removed key stays removed. Append-only structures such as the comment thread need none of this. Anything with deletion does.

## What the community settled on, and where it still argues

Settled:

- **Owned fields are the default for data models.** The Book's `User` struct, the standard library's views-only borrowing types and C-CALLER-CONTROL all point the same way.
- **Self-referential structs are restructured, not forced.** Indices, positions or an owner and view split come first; crates are a last resort.
- **Graphs and trees in application code are usually arenas.** The [iterators lesson](/learn/rust/ownership-in-practice/iterators-over-indices) prefers iterators to indices for walking a *sequence*; that preference does not extend to links between nodes, where an index is a handle, not a loop counter.

Argued:

- **How far to push zero-copy.** One camp borrows wherever lifetimes allow, for the allocations saved. The other owns by default and borrows only where a profile shows allocation cost. The measured 30% on JSON ingestion is real and also not the bottleneck of most services.
- **Whether indices are just pointers the borrow checker cannot see.** Critics point out that a stale index is a dangling pointer with the crash removed and the wrong answer left in. Proponents reply that a wrong answer is better than undefined behaviour, that generational keys make staleness detectable, and that newtype ids prevent mixing arenas up within a type.
- **Self-referential crates.** Some teams ban them after the `ouroboros` advisory; others use `self_cell` or `yoke` for zero-copy caches and accept the audited `unsafe`.

This course's position: own by default, and make every lifetime parameter on a struct justify itself as a view. Use typed indices for graphs one structure owns, generational keys as soon as anything is removed, and `Rc` only when ownership is genuinely shared. Reach for a self-referential crate only after positions and an owner and view split have both failed, and prefer `self_cell` when you do.

## When to break the rule

- **A borrowing struct in long-lived state is fine when the source is `'static`.** A configuration parsed from `include_str!("defaults.toml")` can be `Config<'static>` and borrow from the binary. A configuration read once at start-up and deliberately leaked with `Box::leak(text.into_boxed_str())` gives a `&'static str` as well: a reasonable trade for a value that lives as long as the process, and a leak per reload if you ever add hot reloading.
- **Hot ingestion paths.** Millions of records per second, each examined and dropped: borrow the fields from the read buffer, use `Cow` for anything JSON may escape, and copy only what you keep.
- **Build-then-discard structures.** A compiler's syntax tree, a one-shot report: arena allocators such as `typed-arena` or `bumpalo` hand out `&'arena` references to nodes that are all freed together, simpler than indices when nothing is removed, at the price of a lifetime parameter on every type that holds one.
- **When a copy is simply cheap.** Holding a handful of short strings, copying them into owned fields is simpler than ranges and costs nanoseconds. Positions are for when the copy is large or frequent.

## How it fails in production

**Symptom: a JSON endpoint returns 400 for a small fraction of requests, with the message `invalid type: string "…", expected a borrowed string`.** Diagnosis: a request struct has a `&'a str` field, and those requests contain an escaped character in that field (a quote in a name, a `\n` in a comment, a non-ASCII character a client chose to escape). Tests passed because test fixtures had no escapes. Fix: `Cow<'a, str>` with `#[serde(borrow)]` for any field that can contain user text, or an owned `String`; keep `&'a str` for identifiers whose format you control, and add a fixture with an escape to the test suite.

**Symptom: after a delete, a user sees another user's item, or an update lands on the wrong record; nothing panics.** Diagnosis: an index arena with removal and plain `usize` ids; `swap_remove` or slot reuse made a stored id point at a different node. The bug is memory-safe, so neither the compiler nor a sanitiser reports it. Fix: generational keys (`slotmap`), or never reusing slots (tombstones) in structures that keep ids beyond one operation.

**Symptom: a request spins one core at 100% and never returns; the stack shows a loop walking parent links.** Diagnosis: indices can express a cycle that references could not, and a "move node" operation made a node its own ancestor. Every walk to the root now loops forever. Fix: check the invariant at the mutation (walk the destination's ancestors and refuse the move if the node is among them), and give walks a depth bound in code that handles untrusted input. The "Fix it" exercise below makes you write that check.

## What a reviewer flags

- **A lifetime parameter on a type stored in application state, a cache or a task.** Own the data; borrow only in views.
- **`&'a mut Thing<'a>`.** One name on a mutable borrow and its contents; split it into two parameters.
- **`'static` added to make an error go away.** Ask where the data really lives; move ownership instead.
- **A struct holding a `String` and references into it.** Positions, or an owner and view split.
- **`&'a str` fields in a request type that carries user text.** `Cow<'a, str>` with `#[serde(borrow)]`, or `String`.
- **Bare `usize` ids, or any id into an arena that supports removal without a generation.** A newtype id; `slotmap` once anything is deleted.
- **A hidden lifetime in a return type** (`-> Request` where `Request<'a>`). Write `Request<'_>`.

## Exercises

```exercise
id: dir-tree-with-parent-links
title: "Fix it: a directory tree whose links are references"
prompt: |
  `Tree` is a port of a Python class where each directory points at its parent and its children.
  It does not compile: a `Dir` cannot hold references to other `Dir`s in the same `Vec`. Following
  the compiler's suggestion to add lifetimes leads to more errors, not fewer, because a directory that
  borrows from `dirs` freezes `dirs`, and `mkdir` and `mv` need to change it.

  Keep the public API (`DirId`, `MoveError`, `Tree` and its methods) and restructure the links so
  that the tree owns all of its data. `parent` should not search the whole tree. `mv` must refuse
  to move the root and to move a directory into itself or anything beneath it, and a refused move
  changes nothing.

  Done when the tests pass and clippy is quiet. Solve it without `Rc`, `Weak`, `RefCell`, `Cell`,
  `unsafe` or leaking memory: those are the next lesson's tools, or none at all.
languages: [rust]
starter:
  rust: |
    /// A handle to one directory in a [`Tree`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct DirId(usize);

    #[derive(Debug, PartialEq, Eq)]
    pub enum MoveError {
        /// The root has no parent to leave.
        Root,
        /// The destination is the directory itself or somewhere inside it.
        IntoOwnSubtree,
    }

    struct Dir {
        name: String,
        parent: Option<&Dir>,
        children: Vec<&Dir>,
    }

    /// An in-memory directory tree. The root's path is "/".
    pub struct Tree {
        dirs: Vec<Dir>,
    }

    impl Default for Tree {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Tree {
        pub fn new() -> Self {
            let root = Dir {
                name: String::new(),
                parent: None,
                children: Vec::new(),
            };
            Tree { dirs: vec![root] }
        }

        pub fn root(&self) -> DirId {
            DirId(0)
        }

        /// Creates `name` inside `parent` and returns the new directory's id.
        pub fn mkdir(&mut self, parent: DirId, name: &str) -> DirId {
            let id = DirId(self.dirs.len());
            self.dirs.push(Dir {
                name: name.to_string(),
                parent: Some(&self.dirs[parent.0]),
                children: Vec::new(),
            });
            self.dirs[parent.0].children.push(&self.dirs[id.0]);
            id
        }

        /// The directory's parent, or `None` for the root.
        pub fn parent(&self, id: DirId) -> Option<DirId> {
            let parent = self.dirs[id.0].parent?;
            let index = self.dirs.iter().position(|d| std::ptr::eq(d, parent))?;
            Some(DirId(index))
        }

        /// The absolute path, such as "/usr/local/bin" ("/" for the root).
        pub fn path(&self, id: DirId) -> String {
            let mut names = Vec::new();
            let mut dir = &self.dirs[id.0];
            while let Some(parent) = dir.parent {
                names.push(dir.name.as_str());
                dir = parent;
            }
            names.reverse();
            format!("/{}", names.join("/"))
        }

        /// The names of the directories directly inside `id`, oldest first.
        pub fn list(&self, id: DirId) -> Vec<&str> {
            self.dirs[id.0]
                .children
                .iter()
                .map(|d| d.name.as_str())
                .collect()
        }

        /// Moves `id`, and everything under it, into `new_parent`.
        pub fn mv(&mut self, id: DirId, new_parent: DirId) -> Result<(), MoveError> {
            let moving = &self.dirs[id.0];
            let Some(old_parent) = moving.parent else {
                return Err(MoveError::Root);
            };
            let mut cursor = Some(&self.dirs[new_parent.0]);
            while let Some(dir) = cursor {
                if std::ptr::eq(dir, moving) {
                    return Err(MoveError::IntoOwnSubtree);
                }
                cursor = dir.parent;
            }
            old_parent.children.retain(|c| !std::ptr::eq(*c, moving));
            self.dirs[new_parent.0].children.push(moving);
            self.dirs[id.0].parent = Some(&self.dirs[new_parent.0]);
            Ok(())
        }
    }
test_file:
  rust: |
    use exercise::*;

    /// / ── usr ── local ── bin
    ///    └─ opt
    fn sample() -> (Tree, DirId, DirId, DirId, DirId) {
        let mut t = Tree::new();
        let usr = t.mkdir(t.root(), "usr");
        let local = t.mkdir(usr, "local");
        let bin = t.mkdir(local, "bin");
        let opt = t.mkdir(t.root(), "opt");
        (t, usr, local, bin, opt)
    }

    #[test]
    fn paths_follow_the_parent_links() {
        let (t, usr, _, bin, _) = sample();
        assert_eq!(t.path(bin), "/usr/local/bin");
        assert_eq!(t.path(usr), "/usr");
    }

    #[test]
    fn the_root_is_slash_and_has_no_parent() {
        let (t, usr, ..) = sample();
        assert_eq!(t.path(t.root()), "/");
        assert_eq!(t.parent(t.root()), None);
        assert_eq!(t.parent(usr), Some(t.root()));
    }

    #[test]
    fn list_shows_children_oldest_first() {
        let (t, ..) = sample();
        assert_eq!(t.list(t.root()), ["usr", "opt"]);
    }

    #[test]
    fn moving_a_directory_moves_its_whole_subtree() {
        let (mut t, usr, local, bin, opt) = sample();
        assert_eq!(t.mv(local, opt), Ok(()));
        assert_eq!(t.path(bin), "/opt/local/bin");
        assert_eq!(t.parent(local), Some(opt));
        assert!(
            t.list(usr).is_empty(),
            "usr should be empty, got {:?}",
            t.list(usr)
        );
        assert_eq!(t.list(opt), ["local"]);
    }

    #[test]
    fn a_directory_cannot_move_into_its_own_subtree() {
        let (mut t, usr, local, bin, _) = sample();
        assert_eq!(t.mv(usr, bin), Err(MoveError::IntoOwnSubtree));
        assert_eq!(t.mv(local, local), Err(MoveError::IntoOwnSubtree));
        assert_eq!(
            t.path(bin),
            "/usr/local/bin",
            "a refused move must change nothing"
        );
    }

    #[test]
    fn the_root_cannot_move() {
        let (mut t, _, _, _, opt) = sample();
        assert_eq!(t.mv(t.root(), opt), Err(MoveError::Root));
    }

    /// Application state must own its data: `Send + 'static`, like anything
    /// handed to `tokio::spawn` or stored in an axum `State`.
    fn keep<T: Send + 'static>(value: T) -> T {
        value
    }

    #[test]
    fn a_tree_owns_its_data_and_can_be_stored() {
        let built = {
            let (t, ..) = sample();
            t
        };
        let mut trees = vec![keep(built)];
        let t = &mut trees[0];
        let etc = t.mkdir(t.root(), "etc");
        assert_eq!(t.path(etc), "/etc");
    }
forbid:
  - pattern: '\b(Rc|Weak|RefCell|Cell)\b'
    message: "Solve this one with handles into the Vec; shared ownership is the next lesson's tool."
  - pattern: '\bunsafe\b'
    message: "No unsafe: the tree can own its data with safe code."
  - pattern: '\bleak\b'
    message: "Leaking memory to get a 'static reference is not a fix for a data structure."
hints:
  - "A `Dir` cannot point at another `Dir` in the same `Vec`, but it can name one. `DirId` already is that name."
  - "With `parent: Option<DirId>` and `children: Vec<DirId>`, `mkdir` pushes the new directory and then pushes its id onto the parent's children; no borrow of one `Dir` is alive while another is changed."
  - "In `mv`, walk up from `new_parent` through the parents; if you meet `id`, the move would create a cycle. Check before you change anything."
time_limit_ms: 3000
```

```exercise
id: borrowed-log-view
title: "Make it idiomatic: borrow in the view, own in the state"
prompt: |
  This log parser works and every test passes, but it copies three `String`s out of every line it
  parses, including lines it throws away a moment later, and `errors_by_target` copies each target
  name it counts. The reviewer asks for the module's rule: borrow in short-lived views, own in
  long-lived state.

  Make `Entry` a borrowed view of its line (a lifetime parameter, and fields that borrow from the
  line rather than owning or copy-on-write strings), and key `errors_by_target`'s map by `&str`
  borrowed from the log. `Monitor` lives in application state and outlives every chunk it is fed:
  decide what it must own.

  Done when the tests still pass, clippy is quiet, `Entry` has a lifetime parameter and no `String`,
  `Box`, `Cow`, `Rc` or `Arc` fields, and no `HashMap<String, …>` is left.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;

    /// One log line, `LEVEL target: message`.
    #[derive(Debug)]
    pub struct Entry {
        pub level: String,
        pub target: String,
        pub message: String,
    }

    pub fn parse(line: &str) -> Option<Entry> {
        let (level, rest) = line.split_once(' ')?;
        let (target, message) = rest.split_once(": ")?;
        Some(Entry {
            level: level.to_string(),
            target: target.to_string(),
            message: message.to_string(),
        })
    }

    /// How many ERROR lines each target logged.
    pub fn errors_by_target(log: &str) -> HashMap<String, usize> {
        let mut counts = HashMap::new();
        for entry in log.lines().filter_map(parse) {
            if entry.level == "ERROR" {
                *counts.entry(entry.target).or_insert(0) += 1;
            }
        }
        counts
    }

    /// The first error seen from a target.
    #[derive(Debug)]
    pub struct Incident {
        pub target: String,
        pub first_message: String,
    }

    /// Lives in application state for the life of the process and is fed the
    /// log one chunk at a time; each chunk is dropped after `ingest` returns.
    #[derive(Debug, Default)]
    pub struct Monitor {
        incidents: Vec<Incident>,
    }

    impl Monitor {
        pub fn ingest(&mut self, chunk: &str) {
            for entry in chunk.lines().filter_map(parse) {
                let known = self.incidents.iter().any(|i| i.target == entry.target);
                if entry.level == "ERROR" && !known {
                    self.incidents.push(Incident {
                        target: entry.target,
                        first_message: entry.message,
                    });
                }
            }
        }

        pub fn incidents(&self) -> &[Incident] {
            &self.incidents
        }
    }
test_file:
  rust: |
    use exercise::*;

    const LOG: &str = "\
    INFO api: started
    ERROR db: connection refused
    WARN cache: miss rate 40%
    ERROR db: timeout after 5s
    ERROR api: upstream: 502 from payments
    ";

    #[test]
    fn parse_splits_level_target_and_message() {
        let e = parse("WARN cache: miss rate 40%").expect("a well-formed line should parse");
        assert_eq!(e.level, "WARN");
        assert_eq!(e.target, "cache");
        assert_eq!(e.message, "miss rate 40%");
    }

    #[test]
    fn the_message_keeps_any_later_colons() {
        let e = parse("ERROR api: upstream: 502").expect("a well-formed line should parse");
        assert_eq!(e.target, "api");
        assert_eq!(e.message, "upstream: 502");
    }

    #[test]
    fn a_malformed_line_is_none() {
        assert!(parse("no colon here").is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn errors_are_counted_per_target() {
        let counts = errors_by_target(LOG);
        assert_eq!(counts.get("db"), Some(&2));
        assert_eq!(counts.get("api"), Some(&1));
        assert_eq!(counts.get("cache"), None, "WARN lines are not errors");
        assert_eq!(counts.len(), 2);
    }

    #[test]
    fn incidents_outlive_the_chunk_they_came_from() {
        let mut monitor = Monitor::default();
        for chunk in [LOG.to_string(), "ERROR db: disk full\n".to_string()] {
            monitor.ingest(&chunk);
        } // every chunk has been dropped here
        let incidents = monitor.incidents();
        assert_eq!(incidents.len(), 2, "one incident per target: {incidents:?}");
        assert_eq!(incidents[0].target, "db");
        assert_eq!(incidents[0].first_message, "connection refused");
        assert_eq!(incidents[1].first_message, "upstream: 502 from payments");
    }

    /// Anything stored in axum's `State` or moved into `tokio::spawn` must be
    /// `Send + Sync + 'static`.
    fn assert_fits_in_app_state<T: Send + Sync + 'static>() {}

    #[test]
    fn a_monitor_can_live_in_application_state() {
        assert_fits_in_app_state::<Monitor>();
    }
forbid:
  - pattern: 'struct\s+Entry\s*\{'
    message: "`Entry` is a view of one line that never outlives the loop reading it: give it a lifetime parameter and borrow its fields from the line."
  - pattern: 'struct\s+Entry\s*<[^>]*>\s*\{[^}]*\b(String|Box|Cow|Rc|Arc)\b'
    message: "`Entry`'s fields should borrow from the line (`&'a str`), not own or copy-on-write their text."
  - pattern: 'HashMap<\s*String'
    message: "The counts are read while the log is still in scope: key them by `&str` borrowed from it instead of copying each target."
hints:
  - "`parse(line: &str) -> Option<Entry<'_>>`: the `'_` says the entry borrows from `line`. `split_once` already returns slices of the line; keep them."
  - "In `errors_by_target`, `entry.target` is now a `&str` that borrows from `log`, so it can be the map key as it is."
  - "An `Incident` must survive the chunk it came from (one of the tests drops every chunk before reading them). The copy belongs exactly where a short-lived `Entry` becomes long-lived state."
time_limit_ms: 3000
```

## Senior signals

- You read a lifetime parameter on a struct as "this is a view", and ask whether the thing really is one before accepting it on a data model.
- You can explain why annotations never extend a lifetime, and show how naming `'a` in a return type changes what callers may do while the machine code stays the same.
- You treat `'static` as "owns its data or borrows from the binary", and fix a `'static` error by moving ownership, not by annotating.
- You recognise a self-referential struct on sight, can give the three reasons it cannot be written (no name for a sibling field, moves copy bytes, mutation reallocates), and reach for positions or an owner and view split before a crate.
- You model trees and graphs one structure owns as typed indices into a `Vec`, know the measured trade against `Rc` (allocations and teardown, not traversal), and switch to generational keys the moment anything is removed.
- You know where zero-copy deserialisation pays (about 30% on JSON ingestion here) and where it breaks (escaped strings in a `&str` field), and use `Cow` with `#[serde(borrow)]` for user text.

## Check yourself

```quiz
- q: |-
    `Parser` holds `input: &'a str`. What happens when you compile this program?

    ```rust fails
    pub struct Parser<'a> {
        input: &'a str,
    }

    impl<'a> Parser<'a> {
        pub fn first_word(&mut self) -> Option<&str> {
            let w = self.input.split_whitespace().next()?;
            self.input = &self.input[w.len()..];
            Some(w)
        }
    }

    fn main() {
        let mut p = Parser { input: "GET /orders" };
        let a = p.first_word();
        let b = p.first_word();
        println!("{a:?} {b:?}");
    }
    ```
  options: ["E0499: `p` is mutably borrowed twice, because each word borrows `p`", "E0515: `first_word` returns a reference to its local `w`", "E0597: the string literal does not live long enough for `'a`", "It prints `Some(\"GET\") Some(\"/orders\")`"]
  answer: 0
  explanation: >-
    With the return type written as Option<&str>, elision ties the result to &mut self, so `a` keeps `p` mutably borrowed while the second call needs it again: E0499. Writing Option<&'a str> says the word borrows from the input rather than from the parser, and the program then compiles and prints both words. The literal is 'static, so it lives long enough, and `w` is a slice of the input, not a local value.
- q: |-
    What does this program print on its second line?

    ```rust
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct User<'a> {
        name: &'a str,
    }

    fn main() {
        let ok = serde_json::from_str::<User>(r#"{"name": "ana"}"#);
        println!("{}", ok.is_ok());
        let quoted = serde_json::from_str::<User>(r#"{"name": "ana \"a\""}"#);
        println!("{}", quoted.is_ok());
    }
    ```
  options: ["`true`: serde allocates an owned copy whenever the string needs decoding", "Nothing: the derive fails, because `&str` fields need `#[serde(borrow)]`", "`false`: an escaped string cannot be borrowed as a slice of the input", "Nothing: it panics, because the escaped name leaves the borrow dangling"]
  answer: 2
  explanation: >-
    A borrowed &str must be a contiguous slice of the input, and the decoded text of an escaped JSON string exists nowhere in the buffer, so serde_json returns an error, "expected a borrowed string", at run time. Only Cow<'a, str> falls back to an owned copy, and only with #[serde(borrow)]. &str fields borrow implicitly, so the derive compiles; nothing panics, the error is a value.
- q: |-
    Reviewing this state type for a web service, what do you ask for first?

    ```rust
    pub struct Config<'a> {
        pub database_url: &'a str,
        pub allowed_origins: Vec<&'a str>,
    }

    #[derive(Clone)]
    pub struct AppState<'a> {
        pub config: std::sync::Arc<Config<'a>>,
    }
    ```
  options: ["Replace `Arc` with `Rc`, since the configuration is never mutated", "Make `Config` own its fields so the state has no lifetime parameter", "Store `Config` behind a `Mutex` so handlers can share it safely", "Add a second lifetime parameter so origins and the URL can differ"]
  answer: 1
  explanation: >-
    Configuration and application state live as long as the process, so they should own their data; the lifetime parameter will otherwise spread to every handler and fail the first time the state must be 'static (a router's state, a spawned task). Rc is not Send, so it cannot be shared across a multi-threaded server. A second lifetime does not address where the text lives, and immutable data shared through Arc needs no Mutex.
- q: |-
    `Lesson` needs to keep its source text and the positions of its headings. Which field types does an experienced reviewer expect?

    ```rust
    pub struct Lesson<'a> {
        source: String,
        headings: Vec<&'a str>,
    }
    ```
  options: ["`source: String` and `headings: Vec<&'static str>` from `Box::leak`", "`source: &'a str` and `headings: Vec<&'a str>`, borrowing a caller's buffer", "`source: Pin<Box<String>>` and `headings: Vec<&'a str>`, so it cannot move", "`source: String` and `headings: Vec<std::range::Range<usize>>`"]
  answer: 3
  explanation: >-
    A struct cannot borrow from its own field: there is no lifetime naming a sibling field, and the move into the struct is rejected while the field is borrowed. Storing byte ranges keeps one owner and rebuilds each &str on demand. Borrowing a caller's buffer turns a long-lived model into a view and pushes the problem outward. Pinning does not give safe code a lifetime for the field, and leaking every source to get 'static references is a memory leak, not a design.
- q: >-
    A graph keeps its nodes in a Vec and its links as plain usize indices. To delete a node, the code calls swap_remove(i). What can go wrong, and what fixes it?
  options: ["swap_remove reallocates the Vec, so every index is invalidated; use a linked list", "The program has undefined behaviour from then on, and Miri is the only way to detect it", "Stored indices to the moved last node now find the wrong node; use generational keys", "Nothing: the borrow checker rejects any index that refers to a removed node"]
  answer: 2
  explanation: >-
    swap_remove moves the last element into the hole, so ids that pointed at the last node now point at index i, and an id for the removed node finds whatever moved there. It is memory-safe, so nothing panics and no tool flags it: the result is wrong data. Generational keys (slotmap) record a generation per slot so stale keys miss; never reusing slots also works. The borrow checker does not know what an index means, and swap_remove does not reallocate.
```
