---
slug: the-standard-traits
title: "The standard traits: the contract your types sign with the ecosystem"
description: Implement Debug, Display, Clone, Eq, Hash, Ord, Default, the conversion traits and the collection traits the way experienced Rust engineers do, knowing each trait's contract and who relies on it, with a derive policy a team can hold, a measured Hash/Eq bug, and the orphan rule with the newtype that answers it.
minutes: 50
difficulty: medium
tags: [rust, traits, derive, hash, ord, conversions, orphan-rule, languages]
---
Python has dunder methods. A class that defines `__eq__`, `__hash__`, `__str__` and `__lt__` works with `==`, `dict`, `print` and `sorted`, because those built-ins call the dunders. Here is a stock-keeping unit from an inventory service:

```python
class Sku:
    def __init__(self, code: str):
        self.code = code.strip()

    @classmethod
    def from_str(cls, s: str) -> "Sku | None":
        letters, _, digits = s.strip().partition("-")
        if len(letters) == 2 and letters.isalpha() and digits.isdigit():
            return cls(s)
        return None

    def __eq__(self, other):
        return self.code.upper() == other.code.upper()

    def __hash__(self):
        return hash(self.code)

    def __str__(self):
        return self.code.upper()
```

Rust has the same arrangement with different names: `==` calls `PartialEq`, `HashMap` calls `Hash` and `Eq`, `{}` calls `Display`, `sort` calls `Ord`. The first port maps each dunder to the nearest Rust thing it can find. It compiles, and the trait impls are faithful to the Python:

```rust
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// Ported from a Python class and its dunder methods.
pub struct Sku {
    code: String,
}

impl Sku {
    /// Python: the `from_str` classmethod. Two letters, a dash, digits.
    pub fn from_str(s: &str) -> Option<Sku> {
        let code = s.trim();
        let (letters, digits) = code.split_once('-')?;
        let ok = letters.len() == 2
            && letters.bytes().all(|b| b.is_ascii_alphabetic())
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit());
        ok.then(|| Sku {
            code: code.to_string(),
        })
    }

    /// Python: `__str__`.
    pub fn to_string(&self) -> String {
        self.code.to_uppercase()
    }
}

/// Python: `__eq__`, which compared `self.code.upper()`.
impl PartialEq for Sku {
    fn eq(&self, other: &Self) -> bool {
        self.code.eq_ignore_ascii_case(&other.code)
    }
}

impl Eq for Sku {}

/// Python: `__hash__`, which returned `hash(self.code)`.
impl Hash for Sku {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.code.hash(state);
    }
}

fn main() {
    let mut stock: HashMap<Sku, u32> = HashMap::new();
    stock.insert(Sku::from_str("AB-12").unwrap(), 5);
    let wanted = Sku::from_str("ab-12").unwrap();
    println!("{} in stock: {:?}", wanted.to_string(), stock.get(&wanted));
}
```

```text
AB-12 in stock: None
```

Clippy 0.1.98 adds two warnings (`should_implement_trait` on `from_str`, `inherent_to_string` on `to_string`), and a reviewer adds four comments:

1. **`Hash` disagrees with `Eq`.** `AB-12` and `ab-12` are equal but hash differently, so the map looks in the wrong place and the five units in stock are invisible. The Python has the same bug, and Python's `dict` fails the same way; the port copied it faithfully.
2. **`from_str` and `to_string` are inherent methods, so nothing generic can find them.** `"AB-12".parse::<Sku>()`, `format!("{sku}")`, `?` with a parse error, and any API bounded by `FromStr` or `Display` see a type without those abilities.
3. **No `Debug`.** The type cannot be printed in a log line with `{:?}`, cannot be compared in `assert_eq!`, and makes every struct that contains it lose its derive too.
4. **`Option` from a parse.** The caller learns that the input was wrong but not why, which is the error lessons' point; `FromStr` comes with an error type.

## The idiom: normalise once, derive the rest

```rust
/// A stock-keeping unit: two letters, a dash, digits, such as `AB-12`.
///
/// Stored in canonical (upper) case, so the derived `Eq`, `Hash` and `Ord`
/// compare the canonical form and agree with each other by construction.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sku(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseSkuError {
    input: String,
}

impl fmt::Display for ParseSkuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` is not a sku (expected two letters, a dash, digits)", self.input)
    }
}

impl Error for ParseSkuError {}

impl FromStr for Sku {
    type Err = ParseSkuError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let code = s.trim();
        let valid = code.split_once('-').is_some_and(|(letters, digits)| {
            letters.len() == 2
                && letters.bytes().all(|b| b.is_ascii_alphabetic())
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
        });
        if valid {
            Ok(Sku(code.to_ascii_uppercase()))
        } else {
            Err(ParseSkuError {
                input: s.to_string(),
            })
        }
    }
}

/// The canonical form, which is also what a user should see.
impl fmt::Display for Sku {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for Sku {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<Sku> for String {
    fn from(sku: Sku) -> String {
        sku.0
    }
}
```

Used the way the rest of the ecosystem expects:

```rust
fn main() -> Result<(), Box<dyn Error>> {
    let mut stock: HashMap<Sku, u32> = HashMap::new();
    stock.insert("AB-12".parse()?, 5);
    let wanted: Sku = "ab-12".parse()?;
    println!("{wanted} in stock: {:?}", stock.get(&wanted));

    let shelf: BTreeSet<Sku> = ["zz-1", "ab-12", "AB-12", "cd-7"]
        .iter()
        .map(|s| s.parse())
        .collect::<Result<_, _>>()?;
    println!("{shelf:?}");

    let owned: String = wanted.into();
    println!("{owned}");
    println!("{}", "AB12".parse::<Sku>().unwrap_err());
    Ok(())
}
```

```text
AB-12 in stock: Some(5)
{Sku("AB-12"), Sku("CD-7"), Sku("ZZ-1")}
AB-12
`AB12` is not a sku (expected two letters, a dash, digits)
```

The design move is the first doc comment. Case-insensitivity is decided once, in the parser, by storing the canonical form. After that, equality is plain string equality, so `PartialEq`, `Eq`, `Hash`, `PartialOrd` and `Ord` can all be derived, and derived impls agree with each other because each one walks the same field the same way. (Parsing into a type that can only hold valid values is the subject of [making illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable).) Then `FromStr` makes `parse` and `?` work, `Display` makes `{}` and `to_string()` work, and `From<Sku> for String` makes `.into()` work. None of those call sites mention `Sku`'s own methods: they go through traits, which is how generic code in other crates reaches your type.

## The contracts, and who relies on them

Implementing a standard trait is a promise, and some promises are stronger than the signature says. These are the ones code outside your crate leans on:

| Trait | What implementing it promises | Who relies on it |
|---|---|---|
| `Debug` | A developer-facing representation, never empty | `{:?}`, `assert_eq!`, `unwrap` and `expect` messages, `#[derive(Debug)]` on containing types, `dbg!` |
| `Display` | One canonical user-facing text | `{}`, `to_string()`, error reports, `anyhow`'s context chain |
| `Clone` | An independent value equal to the original | `.clone()`, `#[derive(Clone)]` on containers, `Arc::make_mut`, `Cow` |
| `PartialEq` / `Eq` | `==` is symmetric and transitive; `Eq` adds reflexive (`a == a`), which floats are not | `assert_eq!`, `contains`, `dedup`, map keys |
| `Hash` | `a == b` implies `hash(a) == hash(b)` | `HashMap`, `HashSet` |
| `PartialOrd` / `Ord` | `Ord` is a total order consistent with `Eq` and with `partial_cmp` | `sort`, `BTreeMap`, `BinaryHeap`, `max`, `min_by_key` |
| `Default` | A sensible value with no input | `unwrap_or_default`, `mem::take`, `#[derive(Default)]` on containers, `..Default::default()` |
| `From<T>` | An infallible, lossless, value-preserving conversion | `?` (through `From::from`), `.into()`, `T: Into<U>` bounds |
| `FromStr` | Parsing from text, with an error type | `str::parse`, configuration and CLI crates |
| `Borrow<T>` | `Eq`, `Ord` and `Hash` give the same answers on the borrowed form | `HashMap::get(&str)` on a `HashMap<String, _>` |
| `IntoIterator`, `FromIterator`, `Extend` | Iterating, building from and adding to the collection | `for`, `collect`, `extend`, `partition`, `unzip` |

The `Eq`/`Hash` and `Ord` rows have a sentence in the standard library's documentation that matters more than any other: violating them is a *logic error*, whose behaviour "is not specified" but must not be undefined behaviour. In practice that means wrong answers, sometimes panics, never a compile error, and never a crash you can point at.

## `Eq` and `Hash` must agree

The `Hash` documentation's section "Hash and Eq" states the rule: if `k1 == k2` then `hash(k1) == hash(k2)`; `HashMap` and `HashSet` both rely on it. The habit breaks it, and the failure is worse than "always wrong". A program that inserts `AB-12` into a fresh `HashSet<Sku>` and then asks for `ab-12`, repeated 100,000 times (each set gets fresh random hash keys; Rust 1.98.1, three runs):

```text
contains("ab-12") was true in 776 of 100000 sets
both spellings stored as separate keys in 99224 of 100000 sets
```

The lookup fails about 99.2% of the time and succeeds about 0.8% of the time (between 763 and 829 per 100,000 across the three runs). The mechanism explains the odd number. `std`'s `HashMap` is a port of Google's SwissTable (its documentation says so): for each slot it keeps 7 bits of the key's hash in a control byte, and a lookup calls `eq` only on slots whose 7 bits match. Two unrelated hashes share those 7 bits about once in 128 tries, 0.78%; only then does `eq` get the chance to say "equal". So the bug passes a quick test most days for some keys, and an integration test that inserted one spelling and read it back with the same spelling never sees it.

Clippy catches half of this family. `derived_hash_with_manual_eq` (correctness, deny by default) fires on `#[derive(Hash)]` next to a hand-written `PartialEq`. When both are hand-written, as in the habit, nothing warns. There are two correct designs:

- **Canonicalise at construction and derive everything**, as `Sku` now does. Best when the canonical form is also the right thing to display.
- **Hash exactly what `eq` compares**, when the original spelling must be kept: a hand-written `Hash` that feeds the hasher the lowercased bytes, as the first exercise asks for. Whatever `eq` ignores (case, a cache field, a timestamp), `hash` must ignore too.

`Borrow` extends the same contract across types. `HashMap<String, u32>::get` accepts a `&str` because `String: Borrow<str>`, and the `Borrow` documentation requires that `Eq`, `Ord` and `Hash` be equivalent for the borrowed and owned forms, which they are: a `String` hashes exactly like its `str`. A case-insensitive type must therefore never implement `Borrow<str>`: a lookup with `"ab-12"` would hash the lowercase text while the stored key hashed the uppercase text. `AsRef<str>` makes no such promise, which is why the idiom implements `AsRef` and not `Borrow`.

## `Ord`: a total order, and the field order matters

`#[derive(PartialOrd, Ord)]` compares fields in declaration order, lexicographically, which is right exactly when the declaration order is the significance order. Declare fields in the order a JSON payload happens to list them and the derive is quietly wrong:

```rust
/// Fields in the order the JSON payload lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub patch: u32,
    pub minor: u32,
    pub major: u32,
}

fn main() {
    let v = |major, minor, patch| Version { patch, minor, major };
    let mut releases = vec![v(1, 4, 0), v(2, 0, 0), v(1, 3, 9)];
    releases.sort();
    let newest = releases.last().unwrap();
    println!("newest: {}.{}.{}", newest.major, newest.minor, newest.patch);
}
```

```text
newest: 1.3.9
```

The same goes for enums: variants compare in declaration order, so `enum Priority { Urgent, High, Normal, Low }` derives `Urgent < Low`. Either declare from least to most, or write `Ord` by hand and say so in a comment.

`Ord` also promises totality: for any two values exactly one of `<`, `==`, `>` holds, consistently with `Eq`. `f64` cannot promise that (NaN is not equal to itself), so it implements only `PartialOrd`, and a struct with an `f64` field cannot derive `Ord`. The standard answer is `f64::total_cmp`, which defines a total order over every bit pattern, NaN included. The tempting answer, `partial_cmp(...).unwrap_or(Ordering::Equal)`, violates the contract, and since Rust 1.81 the standard library's sorts try to detect such violations and panic rather than return arbitrarily ordered data; the production section shows the result.

## `Debug` and `Display`

`Debug` is for developers and should exist on every public type: the Rust API Guidelines' C-DEBUG says all public types implement it, "if there are exceptions, they are rare", and C-DEBUG-NONEMPTY says its output is never empty, even for an empty value (`""` prints as `""` and an empty `Vec` as `[]`). Derive it, with one exception that comes up in every service: a field that holds a secret. A derived `Debug` prints every field, and `Debug` is what `{:?}`, `unwrap` messages and `tracing`'s `?field` syntax all use. This app's configuration derives `Debug` and is safe to log because its secrets are `secrecy::SecretString` (secrecy 0.10.3), whose `Debug` prints `SecretBox<str>([REDACTED])` (`crates/core/src/config.rs`):

```rust repo:crates/core/src/config.rs
#[derive(Debug, Clone)]
pub struct Config {
    /// Address the HTTP server binds to. Railway injects `PORT`.
    pub bind_addr: String,
    pub database_url: SecretString,
```

`Display` is for users, and its documentation says it "cannot be derived": you must decide what the user-facing form is. Implement it when there is one canonical text (a SKU, an amount of money, an IP address, an error message) and not otherwise. A `Ticket` struct has no single obvious user-facing rendering, and a `Display` impl that picks one ("#42 Refund failed (urgent)") turns a UI decision into a trait impl that every caller inherits. `to_string()` comes free from `Display` through a blanket impl; the `ToString` documentation says not to implement `ToString` directly, and clippy's `inherent_to_string` flags an inherent `to_string` that shadows the trait.

## `Clone`, `Copy` and `Default`

`Clone` is cheap to derive and expected of value types; [the clone budget](/learn/rust/ownership-in-practice/the-clone-budget) covers when calling it is right. `Copy` is a different kind of promise. The `Copy` documentation, "When should my type be Copy?", says to implement it whenever you can, then warns that `Copy` is part of the type's public API: if the type might later need a field that is not `Copy` (a `String`, a `Vec`), removing `Copy` breaks every caller that relied on implicit copies. For a public type, derive `Copy` only on things that are values by nature and will stay small: an ID, a `Money` in cents, an enum of fieldless variants.

`Default` promises that a value made from nothing makes sense. That is true of an empty collection, a zero amount, a `Priority::Normal` (enums mark the default variant with `#[default]`, stable since Rust 1.62). It is false of a `Config` with a database URL or a `Client` with a base URL: deriving `Default` there produces an empty URL that compiles, passes code review as "obviously a placeholder" and fails at run time. The Rust API Guidelines' C-COMMON-TRAITS adds a convention: when a no-argument constructor makes sense, provide both `new()` and `Default`, and clippy's `new_without_default` reminds you.

## Conversions

| Trait | Promises | Use it for |
|---|---|---|
| `From<T>` / `Into<T>` | Infallible, lossless, value-preserving | Wrapping (`From<io::Error> for MyError`), widening (`u64: From<u32>`), unwrapping a newtype (`From<Sku> for String`) |
| `TryFrom<T>` / `TryInto<T>` | Fallible, with `type Error` | Narrowing (`u16: TryFrom<u32>`), validating constructors |
| `FromStr` | Parsing text, with `type Err` | Anything with a textual form; enables `s.parse::<T>()` |
| `AsRef<T>` / `AsMut<T>` | A cheap reference conversion, no other promise | `impl AsRef<str> for Sku`, `AsRef<Path>`, `AsRef<[u8]>` |
| `Borrow<T>` | `AsRef` plus identical `Eq`, `Ord`, `Hash` | Map keys looked up by a borrowed form |
| `ToOwned` | The owned form of a borrowed type | `str` to `String`, `[T]` to `Vec<T>`; `Cow` uses it |
| `ToString` | `to_string()` | Never implemented directly: comes from `Display` |

Three rules cover most review comments. **Implement `From`, never `Into`**: the API Guidelines' C-CONV-TRAITS lists `Into` and `TryInto` under "should never be implemented", because the blanket `impl<T, U: From<T>> Into<U> for T` gives you `Into` for free; clippy's `from_over_into` flags the other way round. **`From` must not fail or lose information**: the `From` documentation, "When to implement From", asks for conversions that are infallible, lossless and value-preserving, and says not to provide a `From` that panics; a conversion that can fail is `TryFrom`, and a parse from text is `FromStr`. **`From` is global and invisible**, which [errors as values](/learn/rust/errors-and-types/errors-as-values) works through for error types: every `?` and every `.into()` in every downstream crate can use it.

Implementing these is this lesson's subject; accepting them (`impl AsRef<Path>`, `impl Into<String>` parameters) is [borrowing in signatures](/learn/rust/ownership-in-practice/borrowing-in-signatures)'s.

## Collections: `IntoIterator`, `FromIterator`, `Extend`

A type that holds many things should work in `for` loops and with `collect`, as C-COLLECT asks ("Collections implement `FromIterator` and `Extend`"). A newtype over a `Vec` gets there with four short impls that forward to the `Vec`:

```rust
/// `basket.iter().collect()` and `.collect::<Basket>()` both work.
impl FromIterator<Sku> for Basket {
    fn from_iter<I: IntoIterator<Item = Sku>>(iter: I) -> Self {
        Basket(iter.into_iter().collect())
    }
}

/// `basket.extend(more)`.
impl Extend<Sku> for Basket {
    fn extend<I: IntoIterator<Item = Sku>>(&mut self, iter: I) {
        self.0.extend(iter);
    }
}

/// `for sku in basket` consumes it.
impl IntoIterator for Basket {
    type Item = Sku;
    type IntoIter = std::vec::IntoIter<Sku>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// `for sku in &basket` borrows it.
impl<'a> IntoIterator for &'a Basket {
    type Item = &'a Sku;
    type IntoIter = std::slice::Iter<'a, Sku>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}
```

```rust
fn main() {
    let mut basket: Basket = ["ab-12", "cd-7"].into_iter().map(Sku::new).collect();
    basket.extend([Sku::new("zz-1")]);
    println!("{basket}");
    for sku in &basket {
        print!("{} ", sku.0.len());
    }
    println!();
    let (short, long): (Basket, Basket) = basket.into_iter().partition(|s| s.0.len() < 5);
    println!("short: {short}; long: {long}");
}
```

```text
AB-12, CD-7, ZZ-1
5 4 4 
short: CD-7, ZZ-1; long: AB-12
```

`partition` worked without being asked for: it needs `Default + Extend`, both present. That is the pay-off of implementing the expected traits; every adapter written against them works on your type. Implementing `Iterator` itself is for the iterator type (`slice::Iter` here), not the collection; the naming of `iter`, `iter_mut` and `into_iter` methods is the next lesson's C-ITER.

Operator traits (`Add`, `Sub`, `Mul`, `Neg`, `Index`, and their `…Assign` forms) follow the same logic with one extra rule: implement them only when the operator means what a reader assumes. `Money + Money` is addition; `Money * Money` is meaningless and should not exist; Python's `Path / "dir"` reads well, and Rust's `Path` offers `join` instead. The next lesson treats this as the API Guidelines' C-OVERLOAD. `Deref` is not an operator to borrow for convenience: C-DEREF reserves it for smart pointers, because method resolution follows `Deref` silently, and a newtype that derefs to its inner `Vec` exposes every `Vec` method, including the ones that break its invariant.

## A derive policy

What each derive writes, in one sentence each, and a policy that survives code review:

| Derive | It generates | Policy |
|---|---|---|
| `Debug` | Prints the type name and every field | Always, except types holding secrets: hand-write it or wrap the secret |
| `Clone` | Clones every field | When every field is cloneable and a copy is meaningful (not for handles that must stay unique) |
| `PartialEq`, `Eq` | Field-by-field `==`, in declaration order | When equality is structural; `Eq` whenever no field is a float |
| `Hash` | Hashes every field in order | With `Eq`, when the type may be a key; never with a hand-written `Eq` |
| `PartialOrd`, `Ord` | Lexicographic by field (or variant) declaration order | Only when that order means something; check the order of declaration |
| `Default` | Every field's `Default`, or the `#[default]` variant | When "zero" or "empty" is a valid value |
| `Copy` | Implicit bitwise copies | Small, plain value types that will never need a heap field |
| `Serialize`, `Deserialize` | A wire format from the field names | Data that crosses a boundary; the field names become a public format |

The derive macros have one pitfall that is not about the trait at all. On a generic type, `#[derive(Clone)]` writes `impl<T: Clone> Clone for Handle<T>`, adding a `T: Clone` bound whether or not the fields need it. `rustc -Zunpretty=expanded` (a nightly-only flag; its output is what `cargo expand` shows) on `#[derive(Clone, PartialEq)] struct Handle<T> { inner: Arc<T> }`:

```text
impl<T: ::core::clone::Clone> ::core::clone::Clone for Handle<T> {
    #[inline]
    fn clone(&self) -> Handle<T> {
        Handle { inner: ::core::clone::Clone::clone(&self.inner) }
    }
}
(the PartialEq impls, bounded by T: PartialEq the same way, trimmed)
```

`Arc<T>` is cloneable for any `T`, so the bound is unnecessary, and it bites the first time `T` is something that should not be cloned:

```rust fails
use std::sync::Arc;

/// A cheaply clonable handle: cloning copies the pointer, not the pool.
#[derive(Clone)]
pub struct Handle<T> {
    inner: Arc<T>,
}

impl<T> Handle<T> {
    pub fn new(value: T) -> Self {
        Handle { inner: Arc::new(value) }
    }
}

/// A connection pool cannot be cloned, and should not be.
pub struct Pool;

pub fn share(pool: &Handle<Pool>) -> Handle<Pool> {
    pool.clone()
}
```

```text
error[E0308]: mismatched types
  --> src/lib.rs:19:5
   |
18 | pub fn share(pool: &Handle<Pool>) -> Handle<Pool> {
   |                                      ------------ expected `Handle<Pool>` because of return type
19 |     pool.clone()
   |     ^^^^^^^^^^^^ expected `Handle<Pool>`, found `&Handle<Pool>`
   |
   = note: expected struct `Handle<_>`
           found reference `&Handle<_>`
note: `Handle<Pool>` does not implement `Clone`, so `&Handle<Pool>` was cloned instead
  --> src/lib.rs:19:5
   |
19 |     pool.clone()
   |     ^^^^
help: `Clone` is not implemented because a trait bound is not satisfied
  --> src/lib.rs:5:19
   |
 4 | #[derive(Clone)]
   |          ----- in this derive macro expansion
 5 | pub struct Handle<T> {
   |                   ^ derive introduces an implicit `Pool: Clone` bound
   = help: consider manually implementing `Clone` to avoid the implicit type parameter bounds
(a suggestion to derive Clone for Pool, which is the wrong fix, trimmed)
```

The compiler's own help is the fix: write the impl without the bound.

```rust
use std::sync::Arc;

pub struct Handle<T> {
    inner: Arc<T>,
}

impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Handle {
            inner: Arc::clone(&self.inner),
        }
    }
}
```

The API Guidelines' C-STRUCT-BOUNDS makes the related point about the struct definition: never write derivable traits as bounds on the struct itself (`struct Bad<T: Clone + Debug>`), because adding a bound later is a breaking change while adding a derive is not.

## The orphan rule and newtypes

Here is a natural impl that does not compile:

```rust fails
use std::fmt;

pub struct Sku(pub String);

/// A basket prints as its skus, comma-separated.
impl fmt::Display for Vec<Sku> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let codes: Vec<&str> = self.iter().map(|s| s.0.as_str()).collect();
        write!(f, "{}", codes.join(", "))
    }
}
```

```text
error[E0117]: only traits defined in the current crate can be implemented for types defined outside of the crate
 --> src/lib.rs:6:1
  |
6 | impl fmt::Display for Vec<Sku> {
  | ^^^^^^^^^^^^^^^^^^^^^^--------
  |                       |
  |                       `Vec` is not defined in the current crate
  |
  = note: impl doesn't have any local type before any uncovered type parameters
  = note: for more information see https://doc.rust-lang.org/reference/items/implementations.html#orphan-rules
  = note: define and implement a trait or new type instead
```

The Reference ("Implementations", "Orphan rules") states the rule: an impl is allowed only if the trait or at least one of the types in it is defined in the current crate, with a precise definition of "in it" that `Vec<Sku>` fails (`Sku` inside `Vec` does not make `Vec<Sku>` local; `Box` is the exception, being one of the "fundamental" types). `impl From<Sku> for String` is allowed for the same reason the `Display` impl is not: `Sku` appears as the trait's type parameter, so a local type is in the impl.

The reason is coherence: for any trait and type there must be at most one impl in the whole program. If any crate could implement `Display` for `Vec<Sku>`, two of your dependencies could do it differently and your build would break when you added the second; and the standard library could never add an impl without risking a conflict with someone's crate. The Reference puts it the other way round: the rule is what lets library authors add implementations without fear of breaking downstream code.

The standard answer is a newtype: a one-field struct you own, like `Basket(Vec<Sku>)` above, for which any trait impl is local. It costs nothing at run time (the same layout as the `Vec`), and it gives you a place to put the invariant and the impls. [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials) shows the case this app hits: `ApiError(pub AppError)` exists because `IntoResponse` is axum's and `AppError` is another crate's. The C-COMMON-TRAITS guideline draws the conclusion for library authors: because downstream crates cannot add these impls, a crate that defines a type should implement every common trait that applies, eagerly.

## Marker and auto traits

Some standard traits have no methods; they are facts about a type that the compiler checks. They come up in signatures more often than in impls:

| Trait | Means | Implemented | Taught in |
|---|---|---|---|
| `Send` | Ownership can move to another thread | Automatically, if every field is `Send` | [Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials); the concurrency module |
| `Sync` | `&T` can be shared between threads | Automatically, if every field is `Sync` | The same |
| `Sized` | Size known at compile time | Automatically; `?Sized` opts a parameter out | [Generics, impl Trait and dyn](/learn/rust/traits-and-api-design/traits-generics-and-dyn) |
| `Unpin` | Safe to move after being pinned | Automatically, unless a field is `!Unpin` | The async traits lesson in the concurrency module |
| `Copy` | Duplicated by bitwise copy | Only by derive or impl, never automatically | Above, and [the clone budget](/learn/rust/ownership-in-practice/the-clone-budget) |

Auto traits change silently when a field changes: add an `Rc` field to a public struct and it stops being `Send`, a breaking change nobody wrote on purpose. The API Guidelines' C-SEND-SYNC suggests a test that asserts the bounds, so the change shows up as a failing build: `fn assert_send<T: Send>() {}` called with your type.

## What the community settled on, and where it still argues

The Rust API Guidelines' interoperability and debuggability items are the reference, and they are short:

- **C-COMMON-TRAITS**, "Types eagerly implement common traits": `Copy`, `Clone`, `Eq`, `PartialEq`, `Ord`, `PartialOrd`, `Hash`, `Debug`, `Display`, `Default`, with the orphan rule as the reason it must be you.
- **C-CONV-TRAITS**: `From`, `TryFrom`, `AsRef`, `AsMut` where they make sense; never `Into` or `TryInto`.
- **C-COLLECT**: collections implement `FromIterator` and `Extend`.
- **C-SERDE**: data structures implement `Serialize` and `Deserialize`, behind an optional Cargo feature named `serde` if the crate does not otherwise depend on serde.
- **C-SEND-SYNC**: types are `Send` and `Sync` where possible.
- **C-DEBUG** and **C-DEBUG-NONEMPTY**: every public type is `Debug`, and the output is never empty.
- **C-DEREF**: only smart pointers implement `Deref`.

Two disagreements are worth knowing.

**How eager is eager.** Read literally, C-COMMON-TRAITS asks for all ten traits wherever they apply. Library maintainers in practice treat `Debug`, `Clone`, `PartialEq` and (for keys) `Eq` and `Hash` as near-mandatory, and treat `Copy`, `Ord`, `Default` and `Display` as decisions, because each is a semantic promise that is a breaking change to withdraw. The `Copy` documentation itself recommends caution for types that might grow. This course sides with the maintainers.

**`Serialize` on everything.** C-SERDE asks for serde support on data structures. The counter-argument, made by people who have maintained wire formats, is that deriving `Serialize` on a domain type freezes its field names into every client that stored the JSON: renaming a field is now a breaking change in a format nobody versioned. The common resolution in services is separate types at the boundary (request and response structs that derive serde, converted with `From` to and from domain types); in libraries, the feature-gated derive C-SERDE describes. The services module's lesson on serde covers the boundary types.

This course's derive policy, which the table above summarises: derive `Debug` always (redact secrets); `Clone`, `PartialEq`, `Eq` and `Hash` when the fields allow it and the semantics are structural; `Default` when the zero value is valid; think, and write a comment, before `Copy`, `Ord` and `Serialize` on a public type.

## When to break the rule

- **No `Debug` on purpose.** A type whose every field is secret, or a guard whose state is meaningless to print, can implement `Debug` by hand as `f.debug_struct("ApiKey").finish_non_exhaustive()` (prints `ApiKey { .. }`), which keeps C-DEBUG and C-DEBUG-NONEMPTY without leaking anything.
- **`PartialEq` without `Eq`, and no `Hash`**, for types with a float field. Do not paper over it with a hand-written `Eq` that ignores NaN; if the type must be a key, store the value as an integer (cents, milliseconds) or wrap it in a type that orders by `total_cmp`.
- **A hand-written `Ord` that differs from field order** is fine, documented, and tested against `Eq`: `a.cmp(&b) == Equal` exactly when `a == b`.
- **`Deref` on a newtype**, in a private module, to forward a large read-only API you control. Not in a public type.

## How it fails in production

**Symptom: a cache's hit rate is near zero for some keys and normal for others, and memory keeps growing; deduplication lets "duplicates" through.** Diagnosis: a key type whose `Eq` normalises (case, whitespace, a field it ignores) while `Hash` hashes the raw value, so equal keys land in different slots, as measured above: 99% of lookups for a differently-spelled key miss. Fix: canonicalise at construction and derive both, or make `Hash` feed exactly what `eq` compares. Add a property test that equal values hash equally, since no lint catches two hand-written impls.

**Symptom: a nightly job panics with `user-provided comparison function does not correctly implement a total order`, for some inputs only.** Diagnosis: a sort comparator (or `Ord` impl) that is not a total order, most often a float comparison with NaN papered over:

```rust
use std::cmp::Ordering;

fn main() {
    // Latency scores; a division by zero upstream left some NaNs in.
    let mut scores: Vec<f64> = (0..100)
        .map(|i| if i % 9 == 0 { f64::NAN } else { ((i * 37) % 101) as f64 })
        .collect();
    scores.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    println!("sorted {} scores", scores.len());
}
```

```text
thread 'main' (1242228) panicked at /rustc/48a229ceaefd4985c50990b14116b6d856af0985/library/core/src/slice/sort/shared/smallsort.rs:854:5:
user-provided comparison function does not correctly implement a total order
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
```

With 20 elements the same program printed `sorted 20 scores`; with 50 and 100 it panicked; with 1,000 and 10,000 it sorted without complaint. Detection depends on which comparisons the algorithm happens to make, which is why the panic appears in production on one day's data after months of passing tests. Before Rust 1.81 the same code returned the data in an arbitrary order without a word. Fix: `scores.sort_by(f64::total_cmp)`, or filter the NaNs out at the boundary where they enter.

**Symptom: a database password appears in an error log after a configuration error.** Diagnosis: a `#[derive(Debug)]` struct holding the password as a `String`, logged with `{:?}` by an `unwrap`, an `expect` or a `tracing` field. Fix: hold secrets in a type whose `Debug` redacts (`secrecy::SecretString`, as this app's `Config` does), or hand-write `Debug` for the struct; then search the logs you already have.

## What a reviewer flags

- **A hand-written `PartialEq` next to a derived or hand-written `Hash`.** Check that they compare the same thing, or canonicalise and derive both.
- **Inherent `to_string`, `from_str`, `add`, `eq`.** Implement `Display`, `FromStr`, `Add`, `PartialEq`; clippy's `inherent_to_string` and `should_implement_trait` find them.
- **`impl Into<X> for Y`.** Implement `From<Y> for X` (`from_over_into`).
- **A `From` that can panic or truncate.** It is a `TryFrom` (or a `FromStr`).
- **A public type without `Debug`**, or a `Debug` that prints a secret.
- **`#[derive(Default)]` on a type with no meaningful empty value**, such as a client with a URL.
- **`#[derive(PartialOrd, Ord)]` on a struct or enum declared in the wrong order.**
- **`#[derive(Clone)]` on a generic wrapper around `Arc<T>` or `Rc<T>`.** Write the impl without the `T: Clone` bound.
- **`Deref` on a newtype to "inherit" the inner type's methods** (C-DEREF).
- **`partial_cmp(..).unwrap()` or `.unwrap_or(Equal)` in a sort.** Use `total_cmp`.

## Exercises

```exercise
id: traits-the-tests-expect
title: "Fix it: give the ticket types the traits their callers rely on"
prompt: |
  A support tool groups tickets by tag and sorts them by priority. The tests are written the way
  callers use these types (`assert_eq!`, `HashMap` keys, `sort_by_key`, `Default`, `Tag::from`), and
  the crate does not compile against them.

  Give each type the traits its callers need, derived wherever a derive is correct. Two of the
  requirements are contracts the compiler cannot check: tags compare without regard to case but keep
  the spelling they were created with, so equal tags must hash equally; and priorities order by
  urgency, `Low` < `Normal` < `High` < `Urgent`, with `Normal` the default.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::collections::HashMap;
    use std::fmt;

    /// A ticket label. Labels are case-insensitive ("Billing" and "billing" are one
    /// label), but each keeps the spelling it was created with, for display.
    #[derive(Clone, Hash)]
    pub struct Tag(String);

    impl PartialEq for Tag {
        fn eq(&self, other: &Self) -> bool {
            self.0.eq_ignore_ascii_case(&other.0)
        }
    }

    impl Eq for Tag {}

    impl fmt::Display for Tag {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl Into<Tag> for &str {
        fn into(self) -> Tag {
            Tag(self.trim().to_string())
        }
    }

    /// How urgent a ticket is.
    #[derive(Clone, Copy)]
    pub enum Priority {
        Urgent,
        High,
        Normal,
        Low,
    }

    pub struct Ticket {
        pub id: u32,
        pub title: String,
        pub priority: Priority,
        pub tags: Vec<Tag>,
    }

    impl Ticket {
        /// A new ticket, at normal priority, with no tags.
        pub fn new(id: u32, title: &str) -> Self {
            Ticket {
                id,
                title: title.to_string(),
                priority: Priority::Normal,
                tags: Vec::new(),
            }
        }

        pub fn tagged(mut self, tag: &str) -> Self {
            self.tags.push(tag.into());
            self
        }
    }

    /// How many tickets carry each tag.
    pub fn tag_counts(tickets: &[Ticket]) -> HashMap<Tag, usize> {
        let mut counts = HashMap::new();
        for ticket in tickets {
            for tag in &ticket.tags {
                *counts.entry(tag.clone()).or_insert(0) += 1;
            }
        }
        counts
    }
test_file:
  rust: |
    use exercise::*;
    use std::cmp::Reverse;
    use std::hash::{DefaultHasher, Hash, Hasher};

    fn hash_of<T: Hash>(value: &T) -> u64 {
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn tags_compare_without_case() {
        assert_eq!(Tag::from("Billing"), Tag::from("billing"));
        assert_ne!(Tag::from("billing"), Tag::from("refund"));
    }

    #[test]
    fn equal_tags_hash_equally() {
        for (a, b) in [
            ("Billing", "billing"),
            ("Billing", "BILLING"),
            ("rEfUnD", "Refund"),
        ] {
            assert_eq!(
                hash_of(&Tag::from(a)),
                hash_of(&Tag::from(b)),
                "{a:?} == {b:?} as tags, so their hashes must be equal too"
            );
        }
    }

    #[test]
    fn tag_counts_merge_spellings() {
        let tickets = [
            Ticket::new(1, "Card declined").tagged("Billing"),
            Ticket::new(2, "Charged twice")
                .tagged("billing")
                .tagged("refund"),
            Ticket::new(3, "Invoice missing").tagged("BILLING"),
        ];
        let counts = tag_counts(&tickets);
        assert_eq!(
            counts.get(&Tag::from("billing")),
            Some(&3),
            "got {counts:?}"
        );
        assert_eq!(
            counts.len(),
            2,
            "one entry per tag, whatever the spelling: {counts:?}"
        );
    }

    #[test]
    fn tags_keep_the_spelling_they_were_created_with() {
        assert_eq!(Tag::from("  Billing ").to_string(), "Billing");
    }

    #[test]
    fn a_ticket_starts_at_the_default_priority() {
        assert_eq!(Priority::default(), Priority::Normal);
        assert_eq!(
            Ticket::new(7, "Refund failed").tagged("billing"),
            Ticket {
                id: 7,
                title: "Refund failed".to_string(),
                priority: Priority::default(),
                tags: vec![Tag::from("Billing")],
            }
        );
    }

    #[test]
    fn priorities_order_by_urgency() {
        assert!(
            Priority::Urgent > Priority::High,
            "Urgent should outrank High"
        );
        assert!(
            Priority::Normal > Priority::Low,
            "Normal should outrank Low"
        );
        let mut queue = vec![
            Ticket {
                priority: Priority::Low,
                ..Ticket::new(1, "Typo on pricing page")
            },
            Ticket {
                priority: Priority::Urgent,
                ..Ticket::new(2, "Checkout down")
            },
            Ticket::new(3, "Export is slow"),
            Ticket {
                priority: Priority::Urgent,
                ..Ticket::new(4, "Payments failing")
            },
        ];
        queue.sort_by_key(|t| (Reverse(t.priority), t.id));
        let order: Vec<u32> = queue.iter().map(|t| t.id).collect();
        assert_eq!(order, [2, 4, 3, 1], "most urgent first, then by id");
    }
hints:
  - "Start with what the compiler lists: `assert_eq!` needs `Debug` and `PartialEq`, `sort_by_key` needs `Ord`, `Priority::default()` needs `Default` (an enum marks its default variant with `#[default]`)."
  - "`Tag::from` needs `impl From<&str> for Tag`. Implement `From` and you get `Into` for free; the reverse is not true."
  - "A derived `Ord` on an enum follows declaration order. Which variant is declared first?"
  - "Clippy refuses `#[derive(Hash)]` next to a hand-written `PartialEq`. Write `Hash` by hand and feed the hasher exactly what `eq` compares: each byte, lowercased (`state.write_u8(b.to_ascii_lowercase())`)."
time_limit_ms: 3000
```

```exercise
id: dunders-to-traits
title: "Make it idiomatic: turn the dunder methods into standard traits"
prompt: |
  `Money` was ported from a Python class with `__str__`, `__add__` and a `from_str` classmethod, and
  the port kept them as inherent methods. Every test passes. But no generic code can use them:
  `"12.50".parse::<Money>()`, `format!("{total}")`, `a + b` and `Money::default()` do not compile.

  Replace the inherent `from_str`, `to_string` and `add` with the standard traits they imitate
  (`FromStr` with `ParseMoneyError` as its error, `Display`, `Add`), and give `Money` a `Default`
  to go with `new`. Keep the behaviour the tests check. The tests import `FromStr` and `Add`, so the
  same calls keep compiling once they resolve to the traits.

  Done when the tests still pass and clippy is quiet, without any `#[allow]` or `#[expect]`.
languages: [rust]
starter:
  rust: |
    /// An amount of money, in cents. Ported from a Python class that had
    /// `__str__`, `__add__` and a `from_str` classmethod.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Money {
        cents: i64,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ParseMoneyError {
        Empty,
        Invalid(String),
    }

    impl Money {
        /// Zero.
        pub fn new() -> Self {
            Money { cents: 0 }
        }

        pub fn from_cents(cents: i64) -> Self {
            Money { cents }
        }

        pub fn cents(&self) -> i64 {
            self.cents
        }

        /// Parses `"12.50"`, `"-3.05"` or `"7"`: dollars, then optionally two digits of cents.
        pub fn from_str(s: &str) -> Result<Money, ParseMoneyError> {
            let s = s.trim();
            if s.is_empty() {
                return Err(ParseMoneyError::Empty);
            }
            let invalid = || ParseMoneyError::Invalid(s.to_string());
            let (negative, digits) = match s.strip_prefix('-') {
                Some(rest) => (true, rest),
                None => (false, s),
            };
            let (dollars, cents) = digits.split_once('.').unwrap_or((digits, "00"));
            if cents.len() != 2 || !cents.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid());
            }
            let dollars: i64 = dollars.parse().map_err(|_| invalid())?;
            let cents: i64 = cents.parse().map_err(|_| invalid())?;
            let total = dollars * 100 + cents;
            Ok(Money {
                cents: if negative { -total } else { total },
            })
        }

        /// `$12.50`, `-$3.05`.
        pub fn to_string(&self) -> String {
            let sign = if self.cents < 0 { "-" } else { "" };
            let abs = self.cents.unsigned_abs();
            format!("{sign}${}.{:02}", abs / 100, abs % 100)
        }

        pub fn add(self, other: Money) -> Money {
            Money {
                cents: self.cents + other.cents,
            }
        }
    }
test_file:
  rust: |
    use exercise::*;
    // These traits are what `from_str` and `add` should come from. Until they do,
    // the inherent methods win and the imports go unused.
    #[allow(unused_imports)]
    use std::ops::Add;
    #[allow(unused_imports)]
    use std::str::FromStr;

    #[test]
    fn parses_dollars_and_cents() {
        assert_eq!(Money::from_str("12.50"), Ok(Money::from_cents(1250)));
        assert_eq!(Money::from_str("7"), Ok(Money::from_cents(700)));
        assert_eq!(Money::from_str(" -3.05 "), Ok(Money::from_cents(-305)));
    }

    #[test]
    fn rejects_what_is_not_an_amount() {
        assert_eq!(Money::from_str(""), Err(ParseMoneyError::Empty));
        for bad in ["12.5", "12.500", "1,50", "$3", "ten"] {
            assert_eq!(
                Money::from_str(bad),
                Err(ParseMoneyError::Invalid(bad.to_string())),
                "{bad:?} should not parse"
            );
        }
    }

    #[test]
    fn shows_a_sign_a_dollar_and_two_digits() {
        assert_eq!(Money::from_cents(1250).to_string(), "$12.50");
        assert_eq!(Money::from_cents(-305).to_string(), "-$3.05");
        assert_eq!(Money::from_cents(7).to_string(), "$0.07");
    }

    #[test]
    fn adds_amounts() {
        let total = Money::from_cents(1250).add(Money::from_cents(-305));
        assert_eq!(total, Money::from_cents(945));
    }

    #[test]
    fn new_is_zero() {
        assert_eq!(Money::new(), Money::from_cents(0));
        assert_eq!(Money::new().cents(), 0);
    }
forbid:
  - pattern: '#\s*!?\[\s*(?:allow|expect)\b'
    message: "Fix what clippy points at rather than silencing it: each warning names the trait to implement."
hints:
  - "Clippy names each trait: `should_implement_trait` for `from_str` and `add`, `inherent_to_string` for `to_string`, `new_without_default` for `new`."
  - "`impl FromStr for Money { type Err = ParseMoneyError; fn from_str(s: &str) -> Result<Self, Self::Err> { ... } }`: the body moves over unchanged."
  - "`Display` writes into the formatter with `write!(f, ...)`; `to_string()` then comes from the standard library's blanket impl."
  - "`impl Add for Money { type Output = Money; ... }`. `#[derive(Default)]` gives zero cents, so `new` can return `Money::default()`."
time_limit_ms: 3000
```

## Senior signals

- You read a trait impl as a promise to code you have not seen, and you can name who relies on each: `HashMap` on `Eq` and `Hash`, `sort` and `BTreeMap` on `Ord`, `?` on `From`, `assert_eq!` on `Debug` and `PartialEq`.
- You canonicalise at construction so that derived impls agree by construction, and you hand-write `Hash` to match a hand-written `Eq` when you cannot.
- You can explain why a broken `Hash` fails 99% of the time rather than always, and why a broken `Ord` panics only on some inputs.
- You treat `Copy`, `Default`, `Ord`, `Display` and `Serialize` on a public type as decisions with a semver cost, and `Debug` as an obligation with a secrets exception.
- You implement `From`, never `Into`; `TryFrom` for anything that can fail; `FromStr` for text; `AsRef` without `Borrow` when equality differs.
- You know the derive macros add `T: Trait` bounds on generic types, and write the impl by hand when the field types do not need them.
- You can state the orphan rule, say why coherence requires it, and reach for a newtype without hesitation.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```rust
    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct Slot {
        minute: u8,
        hour: u8,
    }

    fn main() {
        let slots = [Slot { hour: 9, minute: 30 }, Slot { hour: 10, minute: 0 }];
        let last = slots.iter().max().unwrap();
        println!("{}:{:02}", last.hour, last.minute);
    }
    ```
  options: ["It does not compile: `max` needs `Copy` on `Slot`", "It does not compile: `Ord` cannot be derived on structs", "`10:00`, because `Ord` compares hours before minutes", "`9:30`, because the derive compares `minute` first"]
  answer: 3
  explanation: >-
    A derived Ord compares fields lexicographically in declaration order, so minute is compared first and 30 > 0 makes 9:30 the maximum. Declare hour before minute, or write Ord by hand. Ord derives on structs whose fields are all Ord, and Iterator::max works on references, so no Copy is needed.
- q: |-
    What happens when you build this?

    ```rust fails
    use std::rc::Rc;

    #[derive(Clone)]
    pub struct Shared<T> {
        items: Rc<Vec<T>>,
    }

    pub struct Connection;

    pub fn again(s: &Shared<Connection>) -> Shared<Connection> {
        s.clone()
    }
    ```
  options: ["It compiles, but `clone` deep-copies the `Vec`", "It fails: `Rc` cannot be a field of a generic struct", "It compiles: `Rc<Vec<T>>` is `Clone` for any `T`", "It fails: the derive requires `Connection: Clone`"]
  answer: 3
  explanation: >-
    #[derive(Clone)] on a generic struct generates impl<T: Clone> Clone for Shared<T>, whatever the fields need. Connection is not Clone, so Shared<Connection> is not Clone, and s.clone() clones the reference instead, giving E0308 with a note that the derive introduced an implicit Connection: Clone bound. Writing impl<T> Clone for Shared<T> by hand, with Rc::clone, fixes it. Cloning an Rc never deep-copies.
- q: |-
    A reviewer is asked to check this key type for a `HashMap`. Which line is the bug?

    ```rust
    use std::hash::{Hash, Hasher};

    pub struct Email(String);

    impl PartialEq for Email {
        fn eq(&self, other: &Self) -> bool {
            self.0.to_lowercase() == other.0.to_lowercase() // line A
        }
    }
    impl Eq for Email {}

    impl Hash for Email {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.0.hash(state); // line B
        }
    }
    ```
  options: ["Line B: it hashes the raw text while `eq` ignores case", "Line A: `to_lowercase` allocates, so `eq` must not use it", "Line A: `eq` must compare the raw strings to be correct", "Neither: clippy would reject the pair if they disagreed"]
  answer: 0
  explanation: >-
    Equal values must hash equally. "A@x.io" and "a@x.io" are equal under line A but hash differently under line B, so a HashMap misses them most of the time and stores both. Hash the lowercased text (or store the email lowercased and derive both). Case-insensitive equality is a legitimate design, and clippy's derived_hash_with_manual_eq only fires when Hash is derived, not when both impls are hand-written. The allocation is a performance point, not the bug.
- q: >-
    Which of these impls does the orphan rule reject, in a crate that defines `Sku` and `Basket`?
  options: ["`impl FromIterator<Sku> for Basket`", "`impl Ord for Sku`", "`impl std::fmt::Display for Vec<Sku>`", "`impl From<Sku> for String`"]
  answer: 2
  explanation: >-
    Display and Vec are both foreign, and Sku inside Vec does not make Vec<Sku> local (only fundamental types such as Box are treated that way), so rustc reports E0117. From<Sku> for String is allowed because the local type Sku appears as the trait's type parameter. The other two implement a foreign trait for a local type. The fix is a newtype such as Basket.
- q: >-
    A public library type is `pub struct ApiKey(String)`. Which derive does a reviewer push back on first?
  options: ["`Debug`, because it prints the key into every log", "`Clone`, because keys should never be copied in memory", "`Hash`, because keys must not be used as map keys", "`PartialEq`, because comparing keys leaks timing"]
  answer: 0
  explanation: >-
    A derived Debug prints the field, and Debug is what {:?}, unwrap messages and tracing's ? fields use, so the key ends up in logs. Keep C-DEBUG with a hand-written Debug that prints ApiKey { .. } via finish_non_exhaustive, or hold the key in a redacting type such as secrecy::SecretString. Clone and Hash are ordinary needs; timing-safe comparison matters when checking a secret against input, which is a separate API, not a reason to drop PartialEq.
- q: >-
    On Rust 1.98, a job sorts a `Vec<f64>` with `sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal))`, and the data sometimes contains NaN. What happens?
  options: ["It does not compile: `f64` is not `Ord`", "NaNs are always sorted to the end of the vector", "It may panic, depending on the data, with a total-order message", "NaNs compare equal to everything, so the order is still correct"]
  answer: 2
  explanation: >-
    Treating NaN as equal to everything breaks transitivity, so the comparator is not a total order. Since Rust 1.81 the sorts try to detect that and panic with "user-provided comparison function does not correctly implement a total order"; whether they notice depends on the comparisons made, so some inputs sort silently into an arbitrary order and others panic. sort_by takes any comparator, so it compiles. Use f64::total_cmp.
```
