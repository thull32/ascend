---
slug: the-api-guidelines
title: "The Rust API Guidelines as a review checklist"
description: Review a crate's public API the way maintainers do, item by item against the Rust API Guidelines' checklist, with naming that promises cost and ownership, builders in both ecosystem styles, #[must_use], sealed traits, generic and concrete parameters, and documentation that compiles, plus an honest account of where the Guidelines have aged.
minutes: 55
difficulty: hard
tags: [rust, api-design, naming, builders, must-use, sealed-traits, documentation, languages]
---
A team is wrapping a geocoding service in a small crate so three services can share it. The service allows ten requests per second per key. The engineer who writes it ships Python every day, and the Python client it replaces looked like this:

```python
class GeoClient:
    def __init__(self, base_url, api_key, timeout=10, max_retries=3, session=None):
        self.base_url = base_url
        self.api_key = api_key
        self.timeout = timeout
        self.max_retries = max_retries
        self.calls_made = 0
        self._cache = {}

    def get_base_url(self):
        return self.base_url

    def search(self, query: str) -> list[Place]:
        ...  # raises requests.HTTPError on failure
```

The first Rust version compiles, its tests pass, and `cargo clippy` with the default lints prints nothing:

```rust
#[derive(Clone)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

/// How the client reaches the network. Tests pass a fake.
pub trait Transport {
    fn get(&self, url: &str) -> Result<String, String>;
}

pub struct GeoClient {
    pub base_url: String,
    pub api_key: String,
    pub timeout: Duration,
    pub max_retries: u32,
    pub calls_made: u32,
    cache: HashMap<String, Vec<Place>>,
    transport: Box<dyn Transport>,
}

impl GeoClient {
    pub fn new(
        base_url: &str,
        api_key: &str,
        timeout_secs: u64,
        max_retries: u32,
        transport: Box<dyn Transport>,
    ) -> GeoClient {
        GeoClient {
            base_url: base_url.to_string(),
            api_key: api_key.to_string(),
            timeout: Duration::from_secs(timeout_secs),
            max_retries,
            calls_made: 0,
            cache: HashMap::new(),
            transport,
        }
    }

    pub fn get_base_url(&self) -> String {
        self.base_url.clone()
    }

    pub fn get_calls_made(&self) -> u32 {
        self.calls_made
    }

    pub fn as_url(&self, query: &str) -> String {
        format!("{}/search?q={}&key={}", self.base_url, query, self.api_key)
    }

    /// Searches for places. Returns false if the request failed.
    pub fn search(&mut self, query: String, results: &mut Vec<Place>) -> bool {
        if let Some(hit) = self.cache.get(&query) {
            results.extend(hit.iter().cloned());
            return true;
        }
        self.calls_made += 1;
        let Ok(body) = self.transport.get(&self.as_url(&query)) else {
            return false;
        };
        let places: Vec<Place> = body.lines().filter_map(parse_place).collect();
        results.extend(places.iter().cloned());
        self.cache.insert(query, places);
        true
    }

    pub fn cached_places(&self) -> HashMap<String, Vec<Place>> {
        self.cache.clone()
    }
}

pub fn remaining_quota(client: &GeoClient) -> u32 {
    10u32.saturating_sub(client.calls_made)
}

pub fn save_csv(places: &Vec<Place>, file: &mut File) -> std::io::Result<()> {
    for p in places {
        writeln!(file, "{},{},{}", p.name, p.lat, p.lon)?;
    }
    Ok(())
}
```

Every line of it is a reasonable translation. The exceptions became a `bool`, because the author had not yet met error enums, and the returned list became an out-parameter, "to save an allocation". Turning on clippy's `pedantic` group adds eight warnings: six `must_use_candidate` and two `missing_errors_doc`. Neither the compiler nor the linter has an opinion about the rest, and the rest is what a maintainer of a published crate spends the review on.

## The checklist is the review

The Rust API Guidelines come in two parts: topical chapters that explain each guideline, and a one-page checklist that, in the Guidelines' own words, is "suitable for quick scanning during crate reviews". Each item has an identifier such as C-GETTER, and that identifier is how reviewers cite it: "C-NO-OUT: return the places" is a complete review comment, because the author can open the chapter and read the reasoning. The way to use it is literal. Open the checklist, go down it in order (naming, interoperability, macros, documentation, predictability, flexibility, type safety, dependability, debuggability, future proofing, necessities), and for each item ask whether the public API passes.

Here is that pass over `GeoClient`, in checklist order. Items that pass are left out, except one worth recording; items another lesson owns link to it.

| Item | Finding | Change |
|---|---|---|
| C-CONV | `as_url` formats and allocates; `as_` promises a free view | Not a conversion at all: make it private (`url_for`); it also embeds the key |
| C-GETTER | `get_base_url`, `get_calls_made` | `base_url()`, `calls_made()`; return `&str`, not a cloned `String` |
| C-COMMON-TRAITS | `Place` has no `Debug` or `PartialEq`; tests cannot `assert_eq!` | Derive them ([the standard traits](/learn/rust/traits-and-api-design/the-standard-traits)) |
| C-GOOD-ERR | `bool` and `Result<_, String>` as errors | A `#[non_exhaustive]` error enum ([library errors with thiserror](/learn/rust/errors-and-types/library-errors-with-thiserror)) |
| C-RW-VALUE | `save_csv` takes `&mut File` | Take `W: Write` by value; callers pass `&mut file` |
| C-FAILURE | `search` does not say when it fails | An `# Errors` section on every fallible public function |
| C-EXAMPLE | No examples | A crate-level example, compiled as a doc test |
| C-METHOD | `remaining_quota(client: &GeoClient)` | A method: `client.remaining_quota()` |
| C-NO-OUT | `search(&mut self, …, results: &mut Vec<Place>) -> bool` | `search(&mut self, query: &str) -> Result<Vec<Place>, GeoError>` |
| C-CTOR, C-BUILDER | `new` with five positional arguments, two of them bare integers | `GeoClient::builder(api_key)` with setters and a fallible `build` |
| C-CALLER-CONTROL | `query: String` is only borrowed until a cache miss | Take `&str` |
| C-GENERIC | `places: &Vec<Place>` | `impl IntoIterator<Item = &Place>` |
| C-OBJECT | `Transport` is boxed as `dyn Transport` | Passes; keep it dyn compatible ([lesson 1](/learn/rust/traits-and-api-design/traits-generics-and-dyn)) |
| C-CUSTOM-TYPE | `timeout_secs: u64` | A `Duration` |
| C-DEBUG | `GeoClient` has no `Debug`, and a derived one would print the key | A hand-written `Debug` that leaves the key out |
| C-STRUCT-PRIVATE | Every field of `GeoClient` is public; callers can reset `calls_made` | Private fields, getters for what callers need |
| C-NEWTYPE-HIDE | `cached_places` returns the cache's `HashMap` (cloned) | `cached()` returning `impl Iterator<Item = (&str, &[Place])>` |

Sixteen findings, and `pedantic` clippy pointed at one of them (C-FAILURE), plus `#[must_use]` candidates the Guidelines never mention. Here is the corrected public surface (the full program is in this lesson's example file); first the builder:

```rust
/// Configures a [`GeoClient`]. Created by [`GeoClient::builder`].
#[must_use = "a builder does nothing until you call `build`"]
#[derive(Debug, Clone)]
pub struct GeoClientBuilder {
    api_key: String,
    base_url: String,
    timeout: Duration,
}

impl GeoClientBuilder {
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into();
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Builds the client.
    ///
    /// # Errors
    ///
    /// [`GeoError::BadBaseUrl`] if the base URL is not `http://` or `https://`.
    pub fn build(self, transport: impl Transport + 'static) -> Result<GeoClient, GeoError> {
        if !self.base_url.starts_with("http://") && !self.base_url.starts_with("https://") {
            return Err(GeoError::BadBaseUrl);
        }
        Ok(GeoClient {
            config: self,
            calls_made: 0,
            cache: HashMap::new(),
            transport: Box::new(transport),
        })
    }
}
```

Then the client's methods, signatures first:

```rust
impl GeoClient {
    /// Starts configuring a client for `api_key`, with the public endpoint and
    /// a 10-second timeout.
    pub fn builder(api_key: impl Into<String>) -> GeoClientBuilder {
        GeoClientBuilder {
            api_key: api_key.into(),
            base_url: "https://geo.example.com/v1".to_string(),
            timeout: Duration::from_secs(10),
        }
    }

    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.config.base_url
    }
```

```rust
    /// Searches for places matching `query`, from the cache when it can.
    ///
    /// # Errors
    ///
    /// [`GeoError::Transport`] if the request fails, and
    /// [`GeoError::BadResponse`] if the reply cannot be parsed.
    pub fn search(&mut self, query: &str) -> Result<Vec<Place>, GeoError> {
```

```rust
    /// The cached results, by query, in no particular order.
    pub fn cached(&self) -> impl Iterator<Item = (&str, &[Place])> {
        self.cache.iter().map(|(q, p)| (q.as_str(), p.as_slice()))
    }
```

And the free function, which has no obvious receiver and so stays a function:

```rust
/// Writes `places` as CSV lines. Pass `&mut file` to keep using the file.
///
/// # Errors
///
/// Whatever error `out` returns.
pub fn write_csv<'a, W: io::Write>(
    places: impl IntoIterator<Item = &'a Place>,
    mut out: W,
) -> io::Result<()> {
    for p in places {
        writeln!(out, "{},{},{}", p.name, p.lat, p.lon)?;
    }
    Ok(())
}
```

A short run with a canned transport, searching twice (the second answer comes from the cache), writing CSV into a `Vec<u8>`, printing the client with `{:?}`, then building with a bad base URL:

```text
Lisbon,38.72,-9.14
GeoClient { base_url: "https://geo.example.com/v1", calls_made: 1, .. }, 9 left
base url must start with http:// or https://
```

The corrected crate is clean under `clippy::pedantic` too. The rest of this lesson takes the checklist's groups in turn and gives the reasoning behind each comment, so that next time you can make it without the table.

## Names promise cost and ownership

C-CASE is the item nobody argues about (types `UpperCamelCase`, functions `snake_case`, acronyms as one word: `Uuid`, not `UUID`), and the compiler's own `non_camel_case_types` and `non_snake_case` lints enforce most of it. The naming items that matter in review are the ones that turn a method name into a promise.

**C-CONV** fixes three prefixes for conversion methods, each with a cost and an ownership pattern:

| Prefix | Cost | Ownership | Standard library |
|---|---|---|---|
| `as_` | Free | borrowed to borrowed | `str::as_bytes`, `String::as_str` |
| `to_` | Expensive | borrowed to borrowed or owned (or owned to owned for `Copy` types) | `str::to_lowercase`, `Path::to_str`, `slice::to_vec` |
| `into_` | Variable | owned to owned | `String::into_bytes`, `BufWriter::into_inner` |

A reader who sees `as_url()` in a hot loop assumes it costs nothing, because `as_` is a view into what is already there. `to_` warns of work: `Path::to_str` is a `to_` method even though it returns a borrow, because it validates UTF-8. `into_` says the receiver is consumed, which is why `into_inner()` is the conventional way out of a wrapper (`BufReader`, `Mutex`). The `as_url` in the review was not a conversion at all, which is the usual finding: a method that computes something from its receiver and an argument is just a method, named for what it returns.

Clippy has a lint for the ownership half of this, `wrong_self_convention` (style, on by default), which flags `into_*` methods taking `&self`, `as_*` methods taking `self` and `to_*` methods taking a non-`Copy` `self` by value. It is silent on public methods unless you configure it. On clippy 0.1.98, a public `fn into_string(&self)` produced no warning; the same method private, or public with `avoid-breaking-exported-api = false` in `clippy.toml`, produced `methods called into_* usually take self by value`. The default exists so that upgrading clippy never asks you to break your published API, and it means the lint is quiet exactly where C-CONV matters most. A library should set the option to `false` until 1.0. No lint checks the cost half: `as_str(&self) -> String` passes everything.

**C-GETTER**: no `get_` prefix. `base_url()`, not `get_base_url()`; `first_mut()`, not `get_first_mut()`. The Guidelines keep `get` for the case where there is "a single and obvious thing" to get (`Cell::get`) and for lookups that can fail (`HashMap::get`, `slice::get` returning `Option`). The prefix is not just noise: in the standard library `get` usually means a lookup that can fail and returns an `Option`, so `get_base_url` reads as fallible.

**C-ITER** and **C-ITER-TY**: a collection's iterator methods are `iter`, `iter_mut` and `into_iter`, returning types named `Iter`, `IterMut` and `IntoIter`, so a reader knows from the name whether items are `&T`, `&mut T` or `T`. Clippy's `iter_not_returning_iterator` (pedantic) catches a method called `iter` that returns something else.

**C-CTOR**: constructors are associated functions, `new` for the primary one, `with_capacity`-style names for variants, `from_*` for *conversion constructors*. The Guidelines draw a precise line between a `from_` constructor and a `From` impl: a `from_` constructor can be `unsafe` (`Box::from_raw`), can take extra arguments (`u64::from_str_radix`), and is right when the input is "a bag of bits" whose meaning only the name supplies (`String::from_utf8`, `u64::from_be`). A `From` impl is right only when the source type alone determines the result. That is why the first exercise's quota parser is `Quota::from_headers`, not `impl From<&[(&str, &str)]>`: it can fail, and a slice of header pairs does not mean "quota" by itself.

## Constructors, builders and `Default`

Three shapes cover construction, and the review question is which one the type needs:

- **`new` with arguments**, when every argument is required and there are few of them (two or three, of different types). `Duration::new(secs, nanos)`.
- **`Default` plus struct-update syntax**, for plain configuration structs with public fields and sensible defaults: `Options { verbose: true, ..Default::default() }`. It costs nothing to write, and it commits you to public fields (C-STRUCT-PRIVATE, below), so it suits passive data, not types with invariants.
- **A builder** (C-BUILDER), when there are many optional settings, settings that must be validated together, or construction has side effects. The builder's constructor takes only what is required (`GeoClient::builder(api_key)`), setters configure the rest, and a terminal method produces the value.

The Guidelines describe two builder styles, and the ecosystem uses both. `std::process::Command` is the non-consuming model, which the Guidelines call preferred: setters take and return `&mut Command` (`arg`, `current_dir`), and the terminal methods take `&mut self` (`spawn`, `output`, `status`), so one `Command` can be configured over several statements and run more than once. reqwest's `ClientBuilder` (reqwest 0.13.5) is the consuming model: every setter takes `self` and returns `Self`, and `build(self) -> Result<Client>` consumes the builder. The Guidelines' rule for choosing: when the terminal method must take ownership of what was configured (here, the builder's settings move into the client as its configuration), all setters should take and return `self`, which keeps one-liners working at the cost of reassignment in conditional code (`builder = builder.timeout(t)`).

Clients that move resources into what they build tend to use the consuming style, reqwest's among them, with a fallible `build` that validates everything at once, which is where an invalid base URL belongs. A builder that tracks in its type which required settings have been provided, so that `build` does not exist until they have, is a typestate builder; [making illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable) shows when that is worth the extra types.

## `#[must_use]`

The Reference ("Diagnostics attributes") lets `#[must_use]` go on structs, enums, unions, functions and traits, with an optional message. When a value of a `#[must_use]` type, or the return value of a `#[must_use]` function, is discarded in a statement, the `unused_must_use` lint warns. The standard library uses it heavily; ignoring five common return values produced these warnings (rustc 1.98.1, messages abridged to their notes):

```text
warning: unused return value of `str::<impl str>::to_uppercase` that must be used
  = note: this returns the uppercase string as a new String, without modifying the original
warning: unused `Map` that must be used
  = note: iterators are lazy and do nothing unless consumed
warning: unused `Result` that must be used
  = note: this `Result` may be an `Err` variant, which should be handled
warning: unused return value of `core::num::<impl usize>::checked_add` that must be used
  = note: this returns the result of the operation, without modifying the original
warning: unused implementer of `Future` that must be used
  = note: futures do nothing unless you `.await` or poll them
```

The pattern in what `std` marks is the rule for your own crate. Mark a function `#[must_use]` when calling it and ignoring the result is certainly a bug: pure functions whose return value is their only effect, especially ones a reader could mistake for in-place mutation (`to_uppercase`, `checked_add`, `saturating_sub`). Mark a type `#[must_use]` when it does nothing until consumed: iterators, futures, builders. reqwest marks its `ClientBuilder` `#[must_use]` and its `RequestBuilder` with the message "RequestBuilder does nothing until you 'send' it". The consuming builder needs it most, because its classic misuse compiles:

```rust
use std::time::Duration;

#[must_use = "a builder does nothing until you call `build`"]
pub struct ClientBuilder {
    timeout: Duration,
}

impl ClientBuilder {
    pub fn new() -> Self {
        ClientBuilder {
            timeout: Duration::from_secs(10),
        }
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn build(self) -> Duration {
        self.timeout
    }
}

fn main() {
    let builder = ClientBuilder::new();
    let slow_network = true;
    if slow_network {
        builder.timeout(Duration::from_secs(60)); // the configured builder is dropped here
    }
}
```

```text
warning: unused `ClientBuilder` that must be used
  --> src/main.rs:29:9
   |
29 |         builder.timeout(Duration::from_secs(60)); // the configured builder is dropped here
   |         ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |
   = note: a builder does nothing until you call `build`
   = note: `#[warn(unused_must_use)]` (part of `#[warn(unused)]`) on by default
help: use `let _ = ...` to ignore the resulting value
```

Without the attribute, the 60-second timeout silently never applies. Two clippy lints in `pedantic` automate the policy: `must_use_candidate` suggests the attribute on public functions that have no side effects, and `return_self_not_must_use` flags methods returning `Self` on types that are not `#[must_use]`. Do not mark functions returning `Result`: the type already is, and clippy's `double_must_use` (style) says so. The API Guidelines do not mention `#[must_use]` at all, which is one measure of how old they are.

## Flexibility: generic or concrete parameters

**C-GENERIC** asks functions to "minimize assumptions about parameters by using generics": `impl IntoIterator<Item = &Place>` instead of `&Vec<Place>` lets callers pass a slice, a `Vec`, an array or a filtered iterator. The cost is the one [lesson 1](/learn/rust/traits-and-api-design/traits-generics-and-dyn) measured, a copy of the function per type, so the rule has a limit: generic where callers really vary, concrete where they do not. A public `write_csv` is called with arrays, vectors and iterator chains; a private helper called from one place is not worth a type parameter.

**C-CALLER-CONTROL** is the ownership version: if a function needs ownership, take it by value and let the caller decide whether to clone or move; if it only reads, borrow. The habit's `search(query: String)` forced every caller to allocate a `String` that the function only needed on a cache miss, so the fix is `&str` and one `to_string()` inside, on the path that stores it. The builder's `base_url(impl Into<String>)` goes the other way: it stores the URL, so it takes ownership, and `Into` lets a caller pass either a `&str` or a `String` it no longer needs without a second copy. (Accepting `impl AsRef`/`impl Into` in signatures is [borrowing in signatures](/learn/rust/ownership-in-practice/borrowing-in-signatures)'s subject.)

**C-RW-VALUE**: generic reader and writer functions take `R: Read` and `W: Write` by value. This looks wrong to a Python engineer (it seems to consume the file), until you see the two impls in `std` that make it work: `impl<R: Read + ?Sized> Read for &mut R` and the same for `Write`. A caller who wants to keep the file passes `&mut file`, which is itself a `Write`. Taking `&mut File`, as the habit did, rejects a `Vec<u8>`, a `TcpStream`, a `BufWriter` and stdout. The Guidelines ask you to say this in the docs, which is why `write_csv`'s comment mentions `&mut file`.

**C-OBJECT**: decide whether a trait will be used as `dyn`, and keep it dyn compatible if so. `Transport` is boxed inside the client, so a future generic method on it would break every caller; lesson 1 covers the rules and the `where Self: Sized` escape hatch.

## Predictability

**C-METHOD**: a function with a clear receiver is a method. `remaining_quota(&client)` becomes `client.remaining_quota()`: discoverable in rustdoc under the type, callable without an import, autoreferenced. Free functions are for operations with no obvious receiver (`write_csv`, `std::mem::swap`).

**C-NO-OUT**: return values, do not fill out-parameters. Rust returns tuples and structs without heap allocation, and the habit's `search` built a `Vec` anyway, so `fn search(…) -> Result<Vec<Place>, GeoError>` costs nothing that `results: &mut Vec<Place>` saved. It also removes three questions the out-parameter raised: is the vector cleared first, what does it hold after a failure, and what does `false` mean. The Guidelines' exception is the real one: a buffer the caller already owns and wants reused, as in `Read::read(&mut self, buf: &mut [u8])`.

**C-SMART-PTR**: smart pointers do not add inherent methods, which is why `Box::into_raw(b)` and `Arc::strong_count(&a)` are associated functions called with the pointer as an argument: a method on `Box<T>` would be confused with a method of the same name on `T`, reached through `Deref`. It concerns you only if you write a smart pointer, and it is the other half of the previous lesson's C-DEREF.

**C-OVERLOAD**: operators mean what they mean. Implement `Mul` only for something that behaves like multiplication, including associativity.

## Future proofing: sealed traits, private fields, hidden types

A public trait makes two promises: that callers can use it as a bound, and that anyone can implement it. The second is what blocks evolution: adding a required method to a public trait is a breaking change, because every downstream impl stops compiling. Some traits are only meant to be implemented by the crate's own types: an `Endpoint` trait for the requests a client knows how to send, `serde_json`'s `Index` for the types that can index a `Value`. **C-SEALED** is the pattern for those:

```rust fails
pub mod geo {
    /// An endpoint of the Geo API: a request the client knows how to send.
    ///
    /// This trait is sealed: only the request types in this crate implement it,
    /// so new methods can be added in a minor release.
    pub trait Endpoint: sealed::Sealed {
        fn path(&self) -> String;
    }

    pub struct Search {
        pub query: String,
    }

    pub struct Reverse {
        pub lat: f64,
        pub lon: f64,
    }

    impl Endpoint for Search {
        fn path(&self) -> String {
            format!("/search?q={}", self.query)
        }
    }

    impl Endpoint for Reverse {
        fn path(&self) -> String {
            format!("/reverse?lat={}&lon={}", self.lat, self.lon)
        }
    }

    mod sealed {
        pub trait Sealed {}
        impl Sealed for super::Search {}
        impl Sealed for super::Reverse {}
    }
}

// Downstream code (here, outside the module) trying to add an endpoint:
pub struct Autocomplete;

impl geo::Endpoint for Autocomplete {
    fn path(&self) -> String {
        "/autocomplete".to_string()
    }
}
```

```text
error[E0277]: the trait bound `Autocomplete: Sealed` is not satisfied
  --> src/lib.rs:41:24
   |
41 | impl geo::Endpoint for Autocomplete {
   |                        ^^^^^^^^^^^^ unsatisfied trait bound
   |
(the lines pointing at the struct and at the two existing Sealed impls trimmed)
note: required by a bound in `Endpoint`
  --> src/lib.rs:6:25
   |
 6 |     pub trait Endpoint: sealed::Sealed {
   |                         ^^^^^^^^^^^^^^ required by this bound in `Endpoint`
   = note: `Endpoint` is a "sealed trait", because to implement it you also need to implement `geo::sealed::Sealed`, which is not accessible; this is usually done to force you to use one of the provided types that already implement it
```

The mechanism is two visibility facts. `Endpoint` requires the supertrait `Sealed`, so an impl of `Endpoint` needs an impl of `Sealed` too. `Sealed` is declared `pub` but lives in a private module, so code outside the crate can use `Endpoint` (a public trait's supertraits are visible in its bounds) but can never name `Sealed` to implement it. The crate can now add methods to `Endpoint` in a minor release; the Guidelines note that removing or changing a public method is still breaking, and ask that the docs say the trait is sealed, as the doc comment above does. rustc 1.98 explains the pattern in its own note.

When does a crate need it? When a trait exists to let generic code accept a closed family of your types (`client.send(endpoint)` for any `Endpoint`), and you expect to grow the trait. When downstream implementations are the point, as with `Transport`, whose implementors include every test's fake, do not seal it: design it to be stable instead, with provided (default) methods for anything you add later.

**C-STRUCT-PRIVATE**: public fields are a promise about representation and give up every invariant. The habit's `pub calls_made` let a caller reset the counter that `remaining_quota` depends on, and `pub api_key` let any code read the key. Public fields are right for passive data in "the C spirit", the Guidelines' phrase, which is why `Place` keeps them: it is a record, with nothing to protect.

**C-NEWTYPE-HIDE**: do not let an implementation type become your API. Returning `HashMap<String, Vec<Place>>` promised that the cache is a `HashMap` forever (and cloned all of it). The Guidelines' answer is a newtype that implements `Iterator`; they add, in a paragraph written for Rust 1.26, that `impl Trait` is more concise but limited. Today `impl Iterator<Item = …>` is the default answer for public functions, and the newtype is for when callers need to name the type (to store it in a struct) or need `Clone` or `Debug` on it.

`#[non_exhaustive]` belongs in the same group, though the Guidelines predate it: on a public error enum ([library errors](/learn/rust/errors-and-types/library-errors-with-thiserror) explains why from day one) and on a public struct you may extend. What else counts as a breaking change, and how visibility and re-exports keep the surface small, is the next lesson's subject.

## Documentation reviewers enforce

Three documentation items get checked in every review of a published crate.

**C-EXAMPLE**: every public item has an example, "within reason", and the Guidelines add that the best examples show *why* someone would use the item, not how to call it. **C-QUESTION-MARK** asks that examples use `?`, because they get copied. A crate-level example on the corrected client, with hidden `#` lines for the setup:

```rust
//! A client for the Geo search API, which allows 10 requests per second per key.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let transport = geo::Canned("Lisbon,38.72,-9.14");
//! let mut client = geo::GeoClient::builder("my-key")
//!     .timeout(std::time::Duration::from_secs(5))
//!     .build(transport)?;
//! for place in client.search("Lisbon")? {
//!     println!("{} at {}, {}", place.name, place.lat, place.lon);
//! }
//! # Ok(())
//! # }
//! ```
```

**C-FAILURE**: function docs have an `# Errors` section, a `# Panics` section when the function can panic, and a `# Safety` section on `unsafe` functions. reqwest's `Client::new` is a model: its `# Panics` section says it panics if a TLS backend cannot be initialised and points to `Client::builder()` for a version that returns the failure instead. Clippy's `missing_errors_doc` and `missing_panics_doc` (both pedantic) find the gaps.

**C-LINK**: prose links to the items it mentions. The Guidelines show HTML-path link targets (`[Deserialize]: trait.Deserialize.html`); rustdoc's intra-doc links (the rustdoc book's "Linking to items by name") made that obsolete, and ``[`GeoError::BadBaseUrl`]`` in the builder's docs above resolves by path and is checked by rustdoc's `broken_intra_doc_links` lint.

Doc examples are compiled and run by `cargo test`, which is what makes them worth writing. Turned into a crate named `geo`, the corrected client's doc example ran (`cargo test --doc`, Rust 1.98.1):

```text
   Doc-tests geo

running 1 test
test src/lib.rs - (line 3) ... ok
```

Then rename the builder's `timeout` setter to `request_timeout`, as a refactor might, and run it again:

```text
running 1 test
test src/lib.rs - (line 3) ... FAILED

failures:

---- src/lib.rs - (line 3) stdout ----
error[E0599]: no method named `timeout` found for struct `GeoClientBuilder` in the current scope
 --> src/lib.rs:8:6
  |
7 |   let mut client = geo::GeoClient::builder("my-key")
  |  __________________-
8 | |     .timeout(std::time::Duration::from_secs(5))
  | |     -^^^^^^^ private field, not a method
  | |_____|
  |
(the summary lines trimmed)
```

A README example would have gone stale silently. A doc test fails the build, which is the strongest argument for C-EXAMPLE: the examples are tests of the API's ergonomics, run on every change.

## What the community settled on, and where the Guidelines have aged

The Guidelines describe themselves (in their introduction) as "authored largely by the Rust library team", "only guidelines, some more firm than others", some "vague and still in development". The repository's history (rust-lang/api-guidelines, read in December 2026) shows how they were made: 268 of its 449 commits date from 2017, when the current guidelines and the checklist were written over a 2014 draft. Since 2022 there have been fourteen commits, all small (a clarified `Drop` rule, a fixed builder example, a `no_std` example, link fixes, CI); the last, in July 2025, replaced a broken link in C-GETTER. David Tolnay wrote 259 of the 449 commits and made 45 of the 81 merges. They are maintained in the sense that pull requests are merged, and frozen in the sense that the guidance has not been revisited.

So read them as the ecosystem's settled core, with four known gaps:

- **Terminology**: C-OBJECT still says "object-safe"; the Reference now calls it dyn compatibility.
- **Missing features**: nothing on `#[must_use]`, `#[non_exhaustive]`, `impl Trait` in argument position, async functions or the 2024 capture rules.
- **Dated mechanics**: C-LINK's HTML link targets, C-NEWTYPE-HIDE's hedged paragraph that begins "Rust 1.26 also introduces the `impl Trait` feature".
- **Enforcement moved to clippy**: much of the checklist now has a lint, though often in `pedantic` or behind configuration, as with `wrong_self_convention` and `avoid-breaking-exported-api`.

What has not aged is the naming (C-CONV, C-GETTER, C-ITER), the trait items, and the future-proofing group, which the standard library follows throughout, as do the crates read for this lesson (reqwest; serde_json, whose sealed `Index` trait is C-SEALED's example). Where crates disagree with the Guidelines, it is usually on C-BUILDER's preference for non-consuming builders, which reqwest and other clients that move resources into the built value do not follow, and on C-SERDE's "implement serde everywhere" (the previous lesson).

This course's position: use the checklist as written for review, in order, citing IDs; add `#[must_use]` and `#[non_exhaustive]` checks that the Guidelines lack; turn on `clippy::pedantic` for library crates and silence individual lints with a reason rather than ignoring the group; set `avoid-breaking-exported-api = false` until 1.0.

## When to break the rule

- **Applications and private modules.** The checklist is for public APIs other teams depend on. A binary's internal module with one caller does not need builders, sealed traits or `# Errors` sections.
- **`get_` when the domain says so.** A method that fetches over the network (`get_user` on an HTTP client) is not a getter, and `fetch_user` or `user` would mislead; HTTP's own verb is a fine name.
- **Out-parameters for reusable buffers** in hot paths: `fn read_frame(&mut self, buf: &mut Vec<u8>) -> io::Result<usize>`, as `std::io::Read` does.
- **Public fields on configuration structs**, with `#[non_exhaustive]` and a `Default`, when the struct is passive data and callers benefit from struct-update syntax.
- **Not sealing a trait you might grow**, if downstream implementations are its purpose; give new methods default bodies instead.

## How it fails in production

**Symptom: after a deploy, a service hits the provider's rate limit within minutes and receives HTTP 429 for the rest of each window.** Diagnosis: the client's `calls_made` was a public field, and a health check written by another team reset it to zero after each probe "to keep the metrics clean"; `remaining_quota` then reported a full budget and the retry loop never backed off. Fix: private fields with read-only getters (C-STRUCT-PRIVATE); the quota is derived from what the client itself observed. Make the rate-limit state the server reports (its `x-ratelimit-*` headers, as the first exercise parses) the source of truth.

**Symptom: a production timeout is ten seconds although the configuration says sixty.** Diagnosis: a consuming builder configured conditionally, `builder.timeout(t);` without reassignment, as in the `#[must_use]` example; the builder type lacked `#[must_use]`, so nothing warned. Fix: `#[must_use]` on every builder type, CI that treats warnings as errors, and a test that reads the configured timeout back through a getter.

**Symptom: a minor release of your crate breaks a downstream build with E0046, "not all trait items implemented".** Diagnosis: you added a required method to a public trait that a downstream crate implements, a major change under the Cargo Book's SemVer rules. Fix: yank, re-release as a major version or give the method a default body; and decide for every public trait whether it is sealed (C-SEALED) or designed for downstream impls.

## What a reviewer flags

- **`get_` getters** (C-GETTER), and getters that clone what they could lend.
- **An `as_` method that allocates, an `into_` method that borrows** (C-CONV).
- **Out-parameters and `bool` success flags** (C-NO-OUT, C-GOOD-ERR).
- **More than three constructor arguments, or bare integers for durations and sizes** (C-BUILDER, C-CUSTOM-TYPE).
- **A builder type or pure function without `#[must_use]`.**
- **`&File`, `&Vec<T>` or `String` parameters** where `W: Write`, an iterator or `&str` would serve (C-RW-VALUE, C-GENERIC, C-CALLER-CONTROL).
- **A free function whose first parameter is the obvious receiver** (C-METHOD).
- **Public fields on a type with invariants; an implementation type in a return position** (C-STRUCT-PRIVATE, C-NEWTYPE-HIDE).
- **A public trait nobody decided to seal or keep open** (C-SEALED).
- **Fallible public functions without `# Errors`, panicking ones without `# Panics`, items without examples** (C-FAILURE, C-EXAMPLE).

## Exercises

```exercise
id: names-that-keep-their-promises
title: "Fix it: give the quota API the names and shapes callers were promised"
prompt: |
  The geocoding client reads the provider's rate-limit headers into a `Quota`. Three services will
  call it, and their authors wrote the tests against the API agreed in review, not against what was
  merged. The crate does not compile against them. Reshape it so it does:

  - Getters follow C-GETTER: `limit()`, `remaining()`, `reset_at()`.
  - `parse_quota` fills an out-parameter and returns `bool` (C-NO-OUT). Replace it with a conversion
    constructor, `Quota::from_headers(&headers)` (C-CTOR: it can fail, so it is not a `From` impl),
    returning `Result<Quota, QuotaError>` that names the first header that is missing or not a number.
  - `as_header_value` allocates a new `String`, which an `as_` method promises not to do (C-CONV).
    Rename it to say what it costs.

  Done when the tests pass, clippy is quiet, and no `get_` method, `&mut Quota` out-parameter or
  `as_` method returning a `String` is left.
languages: [rust]
starter:
  rust: |
    /// The rate-limit state the Geo API reports in its response headers.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Quota {
        limit: u32,
        remaining: u32,
        /// When the window resets, in Unix seconds.
        reset_at: u64,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum QuotaError {
        /// The named header is absent.
        Missing(&'static str),
        /// The named header is present but is not a number.
        Invalid(&'static str),
    }

    const LIMIT: &str = "x-ratelimit-limit";
    const REMAINING: &str = "x-ratelimit-remaining";
    const RESET: &str = "x-ratelimit-reset";

    impl Quota {
        pub fn get_limit(&self) -> u32 {
            self.limit
        }

        pub fn get_remaining(&self) -> u32 {
            self.remaining
        }

        pub fn get_reset_at(&self) -> u64 {
            self.reset_at
        }

        pub fn is_exhausted(&self) -> bool {
            self.remaining == 0
        }

        /// Seconds to wait at time `now` before the next request, or `None` if it can go now.
        pub fn wait_secs(&self, now: u64) -> Option<u64> {
            if self.is_exhausted() {
                Some(self.reset_at.saturating_sub(now))
            } else {
                None
            }
        }

        /// The quota as one header value, for logs and for our own proxy:
        /// `limit=100, remaining=37, reset=1700000000`.
        pub fn as_header_value(&self) -> String {
            format!(
                "limit={}, remaining={}, reset={}",
                self.limit, self.remaining, self.reset_at
            )
        }
    }

    /// Reads the quota from response headers, whose names are case-insensitive.
    /// Returns false, leaving `out` unchanged, if a header is missing or malformed.
    pub fn parse_quota(headers: &[(&str, &str)], out: &mut Quota) -> bool {
        let find = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .and_then(|(_, v)| v.trim().parse::<u64>().ok())
        };
        let (Some(limit), Some(remaining), Some(reset_at)) =
            (find(LIMIT), find(REMAINING), find(RESET))
        else {
            return false;
        };
        let (Ok(limit), Ok(remaining)) = (u32::try_from(limit), u32::try_from(remaining)) else {
            return false;
        };
        *out = Quota {
            limit,
            remaining,
            reset_at,
        };
        true
    }
test_file:
  rust: |
    use exercise::*;

    const OK: [(&str, &str); 3] = [
        ("X-RateLimit-Limit", "100"),
        ("X-RateLimit-Remaining", "37"),
        ("X-RateLimit-Reset", "1700000000"),
    ];

    #[test]
    fn reads_the_three_headers() {
        let quota = Quota::from_headers(&OK).expect("all three headers are valid");
        assert_eq!(quota.limit(), 100);
        assert_eq!(quota.remaining(), 37);
        assert_eq!(quota.reset_at(), 1_700_000_000);
        assert!(!quota.is_exhausted());
    }

    #[test]
    fn a_missing_header_is_named() {
        let headers = [
            ("x-ratelimit-limit", "100"),
            ("x-ratelimit-reset", "1700000000"),
        ];
        assert_eq!(
            Quota::from_headers(&headers),
            Err(QuotaError::Missing("x-ratelimit-remaining"))
        );
    }

    #[test]
    fn a_malformed_header_is_named() {
        let headers = [
            ("x-ratelimit-limit", "lots"),
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "1700000000"),
        ];
        assert_eq!(
            Quota::from_headers(&headers),
            Err(QuotaError::Invalid("x-ratelimit-limit"))
        );
    }

    #[test]
    fn an_exhausted_quota_says_how_long_to_wait() {
        let headers = [
            ("x-ratelimit-limit", "100"),
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "1700000030"),
        ];
        let quota = Quota::from_headers(&headers).expect("valid headers");
        assert!(quota.is_exhausted());
        assert_eq!(quota.wait_secs(1_700_000_000), Some(30));
    }

    #[test]
    fn renders_as_one_header_value() {
        let quota = Quota::from_headers(&OK).expect("valid headers");
        let value: String = quota.to_header_value();
        assert_eq!(value, "limit=100, remaining=37, reset=1700000000");
    }
forbid:
  - pattern: '\bfn\s+get_\w+'
    message: "C-GETTER: Rust getters are named for the field, without a `get_` prefix."
  - pattern: '&\s*mut\s+Quota\b'
    message: "C-NO-OUT: return the `Quota` (in a `Result`) instead of filling one the caller passes in."
  - pattern: 'fn\s+as_\w+\s*\(\s*&\s*self\s*\)\s*->\s*String'
    message: "C-CONV: an `as_` method is a free, borrowed view. One that builds a `String` is a `to_` method."
hints:
  - "Start from the tests: they show every name and return type the callers expect."
  - "A small helper, `fn header<T: FromStr>(headers: &[(&str, &str)], name: &'static str) -> Result<T, QuotaError>`, turns each lookup into one line with `?`: `ok_or` for a missing header, `map_err` for a bad number."
  - "C-CONV: `to_` is for conversions that do work, such as formatting a new `String`."
time_limit_ms: 3000
```

```exercise
id: a-builder-reviewers-approve
title: "Make it idiomatic: the retry policy, ready for review"
prompt: |
  `RetryPolicy` and its builder work, and every test passes. A maintainer reviewing the crate before
  it is published asks for four things:

  - **C-STRUCT-PRIVATE**: `build` rejects zero attempts and a base delay above the cap, but the
    policy's fields are public, so any caller can break both rules after building. Make them
    private; the getters already exist.
  - **`#[must_use]` on the builder**: a consuming builder whose result is dropped silently loses
    the setting (the last test shows the right way to configure one conditionally). Mark the type,
    with a message.
  - **`#[must_use]` on functions whose result is their only effect**: the getters and `delay_for`.
  - **C-FAILURE**: `build` returns a `Result`; its docs need an `# Errors` section saying when.

  Done when the tests still pass, clippy is quiet with `must_use_candidate`,
  `return_self_not_must_use` and `missing_errors_doc` added, no field is `pub`, and there is no
  `#[allow]` or `#[expect]`.
languages: [rust]
starter:
  rust: |
    use std::time::Duration;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum PolicyError {
        /// `max_attempts` was zero: the request would never be sent.
        ZeroAttempts,
        /// `base_delay` was longer than `max_delay`.
        BaseExceedsCap,
    }

    /// How the client retries a request that was rate-limited: exponential
    /// backoff from `base_delay`, capped at `max_delay`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RetryPolicy {
        pub max_attempts: u32,
        pub base_delay: Duration,
        pub max_delay: Duration,
    }

    impl RetryPolicy {
        pub fn builder() -> RetryPolicyBuilder {
            RetryPolicyBuilder {
                max_attempts: 3,
                base_delay: Duration::from_millis(200),
                max_delay: Duration::from_secs(5),
            }
        }

        pub fn max_attempts(&self) -> u32 {
            self.max_attempts
        }

        pub fn base_delay(&self) -> Duration {
            self.base_delay
        }

        pub fn max_delay(&self) -> Duration {
            self.max_delay
        }

        /// The pause before retry number `retry` (1 for the first retry), or
        /// `None` when the attempts are used up.
        pub fn delay_for(&self, retry: u32) -> Option<Duration> {
            if retry == 0 || retry >= self.max_attempts {
                return None;
            }
            let factor = 2u32.saturating_pow(retry - 1);
            Some(self.base_delay.saturating_mul(factor).min(self.max_delay))
        }
    }

    #[derive(Debug, Clone)]
    pub struct RetryPolicyBuilder {
        max_attempts: u32,
        base_delay: Duration,
        max_delay: Duration,
    }

    impl RetryPolicyBuilder {
        pub fn max_attempts(mut self, attempts: u32) -> Self {
            self.max_attempts = attempts;
            self
        }

        pub fn base_delay(mut self, delay: Duration) -> Self {
            self.base_delay = delay;
            self
        }

        pub fn max_delay(mut self, delay: Duration) -> Self {
            self.max_delay = delay;
            self
        }

        /// Checks the settings and builds the policy.
        pub fn build(self) -> Result<RetryPolicy, PolicyError> {
            if self.max_attempts == 0 {
                return Err(PolicyError::ZeroAttempts);
            }
            if self.base_delay > self.max_delay {
                return Err(PolicyError::BaseExceedsCap);
            }
            Ok(RetryPolicy {
                max_attempts: self.max_attempts,
                base_delay: self.base_delay,
                max_delay: self.max_delay,
            })
        }
    }
test_file:
  rust: |
    use exercise::*;
    use std::time::Duration;

    #[test]
    fn the_defaults_are_three_attempts_from_200ms() {
        let policy = RetryPolicy::builder()
            .build()
            .expect("the defaults are valid");
        assert_eq!(policy.max_attempts(), 3);
        assert_eq!(policy.base_delay(), Duration::from_millis(200));
        assert_eq!(policy.max_delay(), Duration::from_secs(5));
    }

    #[test]
    fn delays_double_and_stop_at_the_cap() {
        let policy = RetryPolicy::builder()
            .max_attempts(6)
            .base_delay(Duration::from_secs(1))
            .max_delay(Duration::from_secs(5))
            .build()
            .expect("valid settings");
        let delays: Vec<Option<Duration>> = (1..=6).map(|r| policy.delay_for(r)).collect();
        let secs = |s| Some(Duration::from_secs(s));
        assert_eq!(delays, [secs(1), secs(2), secs(4), secs(5), secs(5), None]);
    }

    #[test]
    fn a_policy_that_never_sends_is_rejected() {
        let built = RetryPolicy::builder().max_attempts(0).build();
        assert_eq!(built, Err(PolicyError::ZeroAttempts));
    }

    #[test]
    fn a_base_delay_above_the_cap_is_rejected() {
        let built = RetryPolicy::builder()
            .base_delay(Duration::from_secs(10))
            .max_delay(Duration::from_secs(1))
            .build();
        assert_eq!(built, Err(PolicyError::BaseExceedsCap));
    }

    #[test]
    fn the_builder_can_be_configured_conditionally() {
        let slow_network = true;
        let mut builder = RetryPolicy::builder();
        if slow_network {
            builder = builder.max_delay(Duration::from_secs(30));
        }
        let policy = builder.build().expect("valid settings");
        assert_eq!(policy.max_delay(), Duration::from_secs(30));
    }
lints: [clippy::must_use_candidate, clippy::return_self_not_must_use, clippy::missing_errors_doc]
forbid:
  - pattern: 'pub\s+[a-z_]\w*\s*:'
    message: "C-STRUCT-PRIVATE: a public field lets callers bypass the checks in `build`. Keep fields private and expose getters."
  - pattern: '#\s*!?\[\s*(?:allow|expect)\b'
    message: "Fix what the lint points at rather than silencing it."
hints:
  - "`#[must_use = \"a builder does nothing until you call `build`\"]` on `RetryPolicyBuilder` also satisfies `return_self_not_must_use` for every setter, and `must_use_candidate` for `RetryPolicy::builder`."
  - "An `# Errors` section is a heading in the doc comment, `/// # Errors`, followed by a sentence per error variant."
time_limit_ms: 3000
```

## Senior signals

- You review a public API against the checklist in order and cite items by ID, so each comment carries its reasoning.
- You read a method name as a promise: `as_` free and borrowed, `to_` costly, `into_` consuming, `get` fallible, no `get_` on getters.
- You choose between `new`, `Default` with struct update, and a builder, and between the `Command` and reqwest builder styles, by what the terminal method must own.
- You put `#[must_use]` on builders, iterators and pure functions, and you know the Guidelines never mention it.
- You can write the sealed-trait pattern from memory, explain why the private supertrait works, and say when a trait should stay open.
- You know which guidelines clippy enforces, which only under `pedantic` or configuration, and which no tool checks.
- You can say who wrote the Guidelines, when, and where practice has moved past them.

## Check yourself

```quiz
- q: >-
    A method on a wrapper type is declared `fn into_inner(&self) -> Vec<u8>` and clones the buffer. What does a reviewer say, citing C-CONV?
  options: ["Rename it `get_inner`, because it is a getter", "Fine: `into_` means the result is owned", "Rename it `as_inner`, since it returns the inner type", "Take `self`, or rename it `to_vec`: `into_` consumes"]
  answer: 3
  explanation: >-
    C-CONV's into_ prefix means owned to owned: the receiver is consumed, which is what lets into_inner hand back the buffer without a copy. A method that borrows and clones is a to_ method (to_vec), which signals cost. as_ promises a free borrowed view, and C-GETTER rules out the get_ prefix for getters.
- q: |-
    What does this print?

    ```rust fails
    #[must_use]
    pub struct Builder {
        retries: u32,
    }

    impl Builder {
        pub fn retries(mut self, n: u32) -> Self {
            self.retries = n;
            self
        }
    }

    fn main() {
        let mut b = Builder { retries: 1 };
        if true {
            b = b.retries(5);
        }
        b.retries(9);
        println!("{}", b.retries);
    }
    ```
  options: ["`1`, because consuming setters work on a copy", "`5`, and the compiler warns about an unused `Builder`", "It does not compile: `b` is used after a move", "`9`, because the last setter wins"]
  answer: 2
  explanation: >-
    b.retries(9) takes b by value and its result is discarded, so the println! reads a moved value: E0382. The reassignment inside the if is how a consuming builder is configured conditionally; the bare call is the classic mistake. Without the println! the same line compiles, and #[must_use] on the type is what warns that the configured builder was thrown away.
- q: |-
    Why can code outside this crate use `Endpoint` as a bound but not implement it?

    ```rust
    pub trait Endpoint: private::Sealed {
        fn path(&self) -> String;
    }

    mod private {
        pub trait Sealed {}
    }
    ```
  options: ["Because `pub` items inside a private module are private", "Because supertraits must always be implemented in the same crate", "Because nothing outside the crate can name `Sealed`", "Because `Endpoint` has no default methods to inherit"]
  answer: 2
  explanation: >-
    Implementing Endpoint requires implementing its supertrait Sealed, and Sealed lives in a private module, so downstream code cannot write its path to implement it. Using Endpoint as a bound needs nothing of the kind. Sealed itself is declared pub, which is what allows it as a supertrait of a public trait; the module, not the trait, is what is private. Supertraits from other crates can normally be implemented anywhere the orphan rule allows.
- q: |-
    Which signature would a reviewer ask to change, citing C-RW-VALUE?

    ```rust
    use std::fs::File;
    use std::io::{self, Read, Write};

    pub fn copy_header<R: Read, W: Write>(src: R, dst: W) -> io::Result<u64> { todo!() }
    pub fn checksum(src: &mut File) -> io::Result<u32> { todo!() }
    pub fn render(out: &mut dyn Write, rows: &[String]) -> io::Result<()> { todo!() }
    ```
  options: ["`render`: `&mut dyn Write` must become `W: Write`", "None: all three follow C-RW-VALUE", "`checksum`: it should take `R: Read` by value", "`copy_header`: taking `R` and `W` by value consumes the caller's file"]
  answer: 2
  explanation: >-
    checksum accepts only a File, so a caller with a TcpStream, a byte slice or a BufReader cannot use it; R: Read by value accepts all of them, and a caller who wants to keep the file passes &mut file, because &mut R implements Read. copy_header is the shape C-RW-VALUE asks for. render's &mut dyn Write is a deliberate trait object, accepting any writer without monomorphisation; it is not the habit the guideline targets.
- q: >-
    A library's public method is `pub fn into_bytes(&self) -> Vec<u8>`. With clippy 0.1.98's default configuration, what does `cargo clippy` report for it?
  options: ["`must_use_candidate`, since it has no side effects", "Nothing: lints that could break a public API skip it by default", "`should_implement_trait`, suggesting `Into<Vec<u8>>`", "`wrong_self_convention`: `into_*` methods take `self` by value"]
  answer: 1
  explanation: >-
    wrong_self_convention is on by default, but clippy's avoid-breaking-exported-api setting, true by default, makes it skip exported methods, so a public into_bytes(&self) produces no warning; the same method private, or with avoid-breaking-exported-api = false in clippy.toml, does. must_use_candidate is in the pedantic group, off by default. Libraries should turn the setting off before 1.0, while renames are still cheap.
- q: >-
    Which statement about the Rust API Guidelines is accurate?
  options: ["They were rewritten for the 2024 edition by the language team", "They are mostly from 2017, rarely revised, and silent on `#[must_use]`", "They require non-consuming builders, which all major crates use", "They are rustc's lint set, enforced by `cargo check`"]
  answer: 1
  explanation: >-
    Most of the repository's commits date from 2017, the substantive guidance has barely changed since, and #[must_use] and #[non_exhaustive] appear nowhere in it; C-OBJECT still says object-safe. The Guidelines are recommendations written largely by the library team, not a lint set. C-BUILDER prefers non-consuming builders but documents consuming ones, and reqwest's ClientBuilder is consuming.
```
