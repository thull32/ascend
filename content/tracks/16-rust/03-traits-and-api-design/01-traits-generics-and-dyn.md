---
slug: traits-generics-and-dyn
title: "Generics, impl Trait and dyn: choosing static or dynamic dispatch"
description: Choose between a generic, impl Trait and a trait object the way experienced Rust engineers do, knowing what monomorphisation and a vtable call cost (measured), how impl Trait captures in the 2024 edition, which traits are dyn compatible, and when an enum beats both.
minutes: 55
difficulty: medium
tags: [rust, traits, generics, dyn, impl-trait, api-design, languages]
---
A pricing service applies discount rules to a basket. In Python the rules are anything with an `apply` method, and a `Protocol` documents that for the type checker:

```python
from typing import Iterable, Iterator, Protocol


class Rule(Protocol):
    def apply(self, cents: int) -> int: ...


class PercentOff:
    def __init__(self, percent: int):
        self.percent = percent

    def apply(self, cents: int) -> int:
        return cents * (100 - self.percent) // 100


def final_price(cents: int, rules: list[Rule]) -> int:
    for rule in rules:
        cents = rule.apply(cents)
    return cents


def better_of(cents: int, a: Rule, b: Rule) -> int:
    return min(a.apply(cents), b.apply(cents))


def discounted(prices: Iterable[int], rules: list[Rule]) -> Iterator[int]:
    return (final_price(p, rules) for p in prices)
```

Every call in that file is dynamic: Python looks `apply` up on the object at run time, whatever the object is. The first Rust version keeps that model, because `Box<dyn Rule>` is the construct that looks most like it. It compiles, and its output is right:

```rust
pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
}

pub struct PercentOff(pub u64);
pub struct FixedOff(pub u64);

impl Rule for PercentOff {
    fn apply(&self, cents: u64) -> u64 {
        cents * (100 - self.0) / 100
    }
}

impl Rule for FixedOff {
    fn apply(&self, cents: u64) -> u64 {
        cents.saturating_sub(self.0)
    }
}

pub fn final_price(cents: u64, rules: &Vec<Box<dyn Rule>>) -> u64 {
    let mut price = cents;
    for rule in rules {
        price = rule.apply(price);
    }
    price
}

pub fn better_of(cents: u64, a: &Box<dyn Rule>, b: &Box<dyn Rule>) -> u64 {
    a.apply(cents).min(b.apply(cents))
}

pub fn discounted<'a>(
    prices: Box<dyn Iterator<Item = u64> + 'a>,
    rules: &'a Vec<Box<dyn Rule>>,
) -> Box<dyn Iterator<Item = u64> + 'a> {
    Box::new(prices.map(move |p| final_price(p, rules)))
}
```

A reviewer leaves four comments.

1. **`&Box<dyn Rule>` makes the caller allocate to lend.** To compare two rules, the caller must first put each in a box, even a `PercentOff` sitting on its stack. `&dyn Rule` accepts a boxed rule and an unboxed one alike. Clippy's `borrowed_box` (complexity, on by default) flags exactly this.
2. **`&Vec<…>` asks for more than it uses.** The function only reads the rules in order, so a slice, `&[Box<dyn Rule>]`, is the honest parameter. (Clippy's `ptr_arg` flags `&Vec<u64>`; on clippy 0.1.98 it stayed quiet for this boxed element type, so the reviewer has to.)
3. **`Box<dyn Iterator>` in and out.** The caller must box an array to call `discounted`, the function allocates again to return, and every item costs a call through a vtable that the optimiser cannot see through. Python's `Iterable[int]` translates to `impl IntoIterator<Item = u64>`, and the returned generator to `impl Iterator<Item = u64>`: same flexibility, no allocation.
4. **Nobody decided whether the set of rules is open.** Python never asks. Rust offers three answers (a generic, a trait object, an enum), and which one is right depends on who adds new rules. Here the rules come from the pricing team's configuration at run time and the promotions crate adds its own types, so the *list* is a genuine case for `dyn`. Most of the habit's other `dyn`s are not.

## Two ways to call a trait method

A call to `rule.apply(price)` compiles to one of two very different things.

With a **generic** (`fn price<R: Rule>(rule: &R, …)`), the compiler stamps out a separate copy of the function for each concrete type it is called with. This is monomorphisation: inside the copy for `PercentOff`, `R` *is* `PercentOff`, so `apply` is an ordinary direct call, and usually it is inlined. With a **trait object** (`&dyn Rule`), there is one copy of the function, and it does not know the type. The reference carries two pointers: one to the data and one to a *vtable*, a static table the compiler builds for each (type, trait) pair. The call loads the method's address from the table and jumps to it.

Here are both, side by side:

```rust
pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
    fn name(&self) -> &'static str;
}

pub struct PercentOff(pub u64);

impl Rule for PercentOff {
    fn apply(&self, cents: u64) -> u64 {
        cents * (100 - self.0) / 100
    }
    fn name(&self) -> &'static str {
        "percent off"
    }
}

fn price_generic<R: Rule>(rule: &R, cents: u64) -> u64 {
    rule.apply(cents)
}

#[inline(never)]
pub fn price_percent(rule: &PercentOff, cents: u64) -> u64 {
    price_generic(rule, cents) // monomorphised for PercentOff, then inlined
}

#[inline(never)]
pub fn price_dyn(rule: &dyn Rule, cents: u64) -> u64 {
    rule.apply(cents) // a call through the vtable
}
```

And the x86-64 the compiler produced (`rustc 1.98.1 -C opt-level=3 --emit asm`, Intel syntax, directives removed and symbol names demangled):

```text
dispatch::price_percent:
	mov	eax, 100
	sub	rax, qword ptr [rdi]
	imul	rax, rsi
	shr	rax, 2
	movabs	rcx, 2951479051793528259
	mul	rcx
	mov	rax, rdx
	shr	rax, 2
	ret

dispatch::price_dyn:
	mov	rax, qword ptr [rsi + 24]
	mov	rsi, rdx
	jmp	rax
```

Read the generic one first. There is no call at all: `apply`'s body was inlined, and once the optimiser could see the `/ 100` it replaced the division with a multiplication by a magic constant and two shifts. The `dyn` one cannot do any of that. `rsi` holds the vtable pointer (the second half of the fat reference), and the function loads the word at offset 24 and jumps to whatever is there.

Offset 24 is the fourth word of the table. On rustc 1.98 a vtable starts with three words of header (the type's drop function, its size, its alignment) followed by one function pointer per method, in declaration order. That layout is an implementation detail, not a promise, but you can watch it; a small program that reads the words behind a `&dyn Rule` for a struct holding a `Vec` printed:

```text
data pointer is &rule:      true
word 0, drop glue present:  true
word 1, size:               32 (size_of::<Tiered>() = 32)
word 2, align:              8
word 3 is Tiered::apply:    true
word 4 is Tiered::name:     true
```

The header is what lets `Box<dyn Rule>` free a value whose type it does not know: drop it through word 0, deallocate with the size and alignment in words 1 and 2. The vtable pointer, for its part, is why every pointer to a trait object is twice the size of a pointer to a known type:

```rust
use std::mem::size_of;
use std::rc::Rc;
use std::sync::Arc;

pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
}

pub struct PercentOff(pub u64);

fn main() {
    println!("&PercentOff            {:>2} bytes", size_of::<&PercentOff>());
    println!("&dyn Rule              {:>2} bytes", size_of::<&dyn Rule>());
    println!("Box<dyn Rule>          {:>2} bytes", size_of::<Box<dyn Rule>>());
    println!("Rc<dyn Rule>           {:>2} bytes", size_of::<Rc<dyn Rule>>());
    println!("Arc<dyn Rule>          {:>2} bytes", size_of::<Arc<dyn Rule>>());
    println!("Option<Box<dyn Rule>>  {:>2} bytes", size_of::<Option<Box<dyn Rule>>>());
}
```

```text
&PercentOff             8 bytes
&dyn Rule              16 bytes
Box<dyn Rule>          16 bytes
Rc<dyn Rule>           16 bytes
Arc<dyn Rule>          16 bytes
Option<Box<dyn Rule>>  16 bytes
```

The vtable pointer is per *pointer*, not per value: the struct itself does not grow, unlike a C++ or Java object that carries its vtable pointer inside it. That is why the same `PercentOff` can be lent as `&PercentOff` to generic code and as `&dyn Rule` to dynamic code without changing its layout.

## What each costs, measured

Both costs are real, and they land in different places.

**Run time.** Ten thousand rules applied to one price and summed, best of seven rounds of 200 passes (`rustc 1.98.1 -C opt-level=3`, Ryzen 9 9950X3D under WSL2; three runs agreed within 0.1 ns):

| How `apply` is reached | Cost per rule |
|---|---|
| Generic over `&[PercentOff]`, inlined into the loop | 0.42 ns |
| Direct call to a function marked `#[inline(never)]` | 0.77 ns |
| `&[&dyn Rule]` pointing into the same `Vec<PercentOff>` | 1.0 ns |
| `&[Box<dyn Rule>]`, one concrete type | 1.0 ns |
| `&[Box<dyn Rule>]`, two types alternating | 1.15 ns |
| An enum of the two rule types, alternating | 0.39 ns |

The second row is the one people skip, and it carries the lesson: most of what `dyn` costs here is not the indirect jump. It is the lost inlining. Forbidding inlining on a plain direct call already costs nearly twice the inlined loop; the vtable adds about a quarter of a nanosecond more, because a modern branch predictor learns where an indirect call goes when the target repeats or alternates. The cost that matters is what the optimiser can no longer do across the call: fold constants, strength-reduce the division, hoist work out of the loop. The enum, which the compiler sees through like a generic, costs what the generic costs.

In proportion: a nanosecond per call is ten microseconds for ten thousand calls; a request that makes even one database round trip waits on the network far longer than that. Dynamic dispatch matters in tight inner loops over millions of elements (a parser's per-byte step, a physics step, a codec), and almost nowhere else.

**Build time and binary size.** Monomorphisation copies code. A program with N metric types, each passed to a 20-line `report` function that sorts and formats them, built with `rustc 1.98.1 -C opt-level=3` (the `.text` size from `size`; build time is the range over three sessions, which differed by up to 40% on this shared machine):

| Types | Generic `report<M: Metric>`: copies, `.text`, build | `report(&[&dyn Metric])`: copies, `.text`, build |
|---|---|---|
| 1 | 1, 358,763 B, 0.3–0.4 s | 1, 359,031 B, 0.3–0.4 s |
| 10 | 10, 366,783 B, 0.4–0.8 s | 1, 363,411 B, 0.3–0.5 s |
| 50 | 50, 398,359 B, 1.4–2.3 s | 1, 378,507 B, 0.4–0.5 s |
| 200 | 200, 517,871 B, 5.0–6.9 s | 1, 436,379 B, 0.7–0.8 s |

(`nm` counted the copies: two hundred `report::<M…>` symbols against one `report`.) Each extra type cost the generic version about 800 bytes of machine code and 25 to 35 ms of optimisation, against about 390 bytes and a few milliseconds for the `dyn` version, whose growth is the per-type vtables and constructors. Scale that to a real codebase, where one generic function calls ten others and each of those is copied too, and you have a common reason a Rust release build is slow: not dispatch, but the same code optimised hundreds of times.

So the folklore has it backwards: dynamic dispatch is rarely the bottleneck at run time, and monomorphisation often is at build time. Choose on design first, compile time second, nanoseconds last.

## `impl Trait` in argument position

`fn log_prices(prices: impl IntoIterator<Item = u64>)` is sugar for a generic: the Reference ("Impl trait type", "Anonymous type parameters") calls it a generic type parameter that is anonymous and does not appear in the function's generic parameter list. It monomorphises exactly like `fn log_prices<I: IntoIterator<Item = u64>>(prices: I)`, so the choice between them is about the signature, not the code.

What it buys is reading order: the bound sits next to the parameter it constrains, and a signature with two or three simple bounds reads like the Python type hints it replaced. What it loses is the name. A caller cannot name the type with a turbofish:

```rust fails
use std::fmt::Display;

pub fn log_prices(prices: impl IntoIterator<Item = impl Display>) {
    for price in prices {
        println!("{price}");
    }
}

pub fn nothing_to_log() {
    log_prices::<Vec<u64>>(Vec::new());
}
```

```text
error[E0107]: function takes 0 generic arguments but 1 generic argument was supplied
  --> src/lib.rs:10:5
   |
10 |     log_prices::<Vec<u64>>(Vec::new());
   |     ^^^^^^^^^^------------ help: remove the unnecessary generics
   |     |
   |     expected 0 generic arguments
   |
note: function defined here, with 0 generic parameters
  --> src/lib.rs:3:8
   |
 3 | pub fn log_prices(prices: impl IntoIterator<Item = impl Display>) {
   |        ^^^^^^^^^^
   = note: `impl Trait` cannot be explicitly specified as a generic argument
```

The caller writes `log_prices(Vec::<u64>::new())` instead, so the loss is usually small. Two consequences are not small. The Reference notes that switching a public function between the two forms changes how many generic arguments it takes, which can break callers who use a turbofish; pick one form for a public API and keep it. And a type that appears twice (`fn merge<T: Ord>(a: Vec<T>, b: Vec<T>) -> Vec<T>`) needs a name, as does anything a `where` clause or a `use<..>` bound must mention.

## `impl Trait` in return position

In return position, `impl Trait` means something else entirely. The *function* picks one concrete type, and the caller sees only that it implements the trait. The Reference ("Abstract return types") states the difference: with a generic `fn foo<T: Trait>() -> T` the caller chooses `T`; with `fn foo() -> impl Trait` the function chooses, and every return path must produce the same concrete type.

That is why it is the idiom for returning iterators and closures. Their real types are unwritable: `discounted`'s return type is a `Map` over the caller's iterator type and a closure type that has no name at all. `impl Iterator<Item = u64>` hides it without boxing anything, and the optimiser still sees through the call. It also lets you change the chain later without changing the signature.

"One concrete type" bites the first time two branches build different chains:

```rust fails
pub struct Order {
    pub id: u64,
    pub cents: u64,
    pub refunded: bool,
}

pub fn ids(orders: &[Order], include_refunded: bool) -> impl Iterator<Item = u64> {
    if include_refunded {
        orders.iter().map(|o| o.id)
    } else {
        orders.iter().filter(|o| !o.refunded).map(|o| o.id)
    }
}
```

```text
error[E0308]: `if` and `else` have incompatible types
  --> src/lib.rs:11:9
   |
 8 | /     if include_refunded {
 9 | |         orders.iter().map(|o| o.id)
   | |         ---------------------------
   | |         |                 |
   | |         |                 the expected closure
   | |         expected because of this
10 | |     } else {
11 | |         orders.iter().filter(|o| !o.refunded).map(|o| o.id)
   | |         ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ expected `Map<Iter<'_, Order>, {closure@...}>`, found `Map<Filter<Iter<'_, Order>, ...>, ...>`
12 | |     }
   | |_____- `if` and `else` have incompatible types
   |
help: you could change the return type to be a boxed trait object
   |
 7 - pub fn ids(orders: &[Order], include_refunded: bool) -> impl Iterator<Item = u64> {
 7 + pub fn ids(orders: &[Order], include_refunded: bool) -> Box<dyn Iterator<Item = u64>> {
   |
(two notes and a second suggestion trimmed)
```

The compiler offers `Box<dyn Iterator>`, which works and allocates. Usually the better fix is one chain whose behaviour depends on the flag: `orders.iter().filter(move |o| include_refunded || !o.refunded).map(|o| o.id)`. When the branches really are different shapes, the box is the honest answer; `itertools::Either` is the allocation-free one for two branches.

### What the opaque type captures, and what changed in 2024

The returned type may hold borrows from the arguments: `discounted` returns an iterator that borrows `rules`. The compiler therefore has to decide which of the function's generic parameters, lifetimes included, the opaque type *captures*, because a captured lifetime keeps the caller's borrow alive for as long as the returned value lives.

The rule changed with the 2024 edition (Rust 1.85). The Reference ("Impl trait type", "Capturing", "2024 Edition differences") and the Edition Guide's chapter "RPIT lifetime capture rules" describe it: return-position `impl Trait` now captures every in-scope generic parameter, lifetimes included. Before 2024, on free functions and inherent methods, a lifetime was captured only if it appeared in the bounds, which is why older code is full of `+ 'a` and `+ '_`. In 2024 `discounted` needs neither. The cost is the opposite case, where the hidden type borrows nothing but the signature takes a reference:

```rust fails
pub struct Order {
    pub id: u64,
    pub cents: u64,
}

/// The ids of large orders, collected so the caller can keep them.
pub fn large_ids(orders: &[Order]) -> impl Iterator<Item = u64> {
    let ids: Vec<u64> = orders.iter().filter(|o| o.cents > 10_000).map(|o| o.id).collect();
    ids.into_iter()
}

fn main() {
    let mut orders = vec![Order { id: 1, cents: 25_000 }];
    let large = large_ids(&orders);
    orders.clear();
    for id in large {
        println!("{id}");
    }
}
```

```text
error[E0502]: cannot borrow `orders` as mutable because it is also borrowed as immutable
  --> src/main.rs:15:5
   |
14 |     let large = large_ids(&orders);
   |                           ------- immutable borrow occurs here
15 |     orders.clear();
   |     ^^^^^^^^^^^^^^ mutable borrow occurs here
16 |     for id in large {
   |               ----- immutable borrow later used here
   |
note: this call may capture more lifetimes than intended, because Rust 2024 has adjusted the `impl Trait` lifetime capture rules
  --> src/main.rs:14:17
   |
14 |     let large = large_ids(&orders);
   |                 ^^^^^^^^^^^^^^^^^^
help: use the precise capturing `use<...>` syntax to make the captures explicit
   |
 7 | pub fn large_ids(orders: &[Order]) -> impl Iterator<Item = u64> + use<> {
   |                                                                 +++++++
```

The same program compiles under edition 2021. The fix is the one the compiler prints: `+ use<>`, precise capturing (stable since Rust 1.82), which lists exactly the parameters the hidden type may use; an empty list says "nothing borrowed". `cargo fix --edition` inserts these bounds when it migrates a crate. Two details from the Reference matter for API design: a `use<..>` bound must name every in-scope *type* parameter, so it cannot be written on a function that also uses `impl Trait` in argument position (those parameters have no names), and the Cargo Book's "SemVer Compatibility" chapter lists capturing more generic parameters in a public function's return type as a major change. Decide what a public `impl Trait` return captures when you publish it.

## Dyn compatibility

Not every trait can be put behind `dyn`. A vtable is a fixed list of function pointers, one per method, so every method that `dyn` exposes must be callable through one pointer without knowing the concrete type. The rules are in the Reference ("Traits", "Dyn compatibility"), which notes that the concept was formerly known as *object safety*; older material, the API Guidelines and the Cargo Book among them, still uses the old name. The ones you hit in practice: a dispatchable method has no type parameters, does not use `Self` except in the receiver, takes `&self`, `&mut self`, `Box<Self>`, `Rc<Self>`, `Arc<Self>` or a `Pin` of one, and is not `async fn` and does not return `impl Trait`; the trait has no associated constants and does not require `Self: Sized`.

Here is how a dyn-compatible trait stops being one. A teammate adds two reasonable methods to `Rule`:

```rust fails
use std::fmt;

pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
    /// The same rule with its amount multiplied, for a promotion week.
    fn scaled(&self, factor: u64) -> Self;
    /// Writes the rule as a line on the receipt.
    fn describe<W: fmt::Write>(&self, out: &mut W) -> fmt::Result;
}

pub struct PercentOff(pub u64);
pub struct FixedOff(pub u64);

impl Rule for PercentOff {
    fn apply(&self, cents: u64) -> u64 {
        cents * (100 - self.0) / 100
    }
    fn scaled(&self, factor: u64) -> Self {
        PercentOff((self.0 * factor).min(100))
    }
    fn describe<W: fmt::Write>(&self, out: &mut W) -> fmt::Result {
        write!(out, "{}% off", self.0)
    }
}

impl Rule for FixedOff {
    fn apply(&self, cents: u64) -> u64 {
        cents.saturating_sub(self.0)
    }
    fn scaled(&self, factor: u64) -> Self {
        FixedOff(self.0 * factor)
    }
    fn describe<W: fmt::Write>(&self, out: &mut W) -> fmt::Result {
        write!(out, "{} cents off", self.0)
    }
}

pub fn final_price(cents: u64, rules: &[Box<dyn Rule>]) -> u64 {
    rules.iter().fold(cents, |price, rule| rule.apply(price))
}
```

```text
error[E0038]: the trait `Rule` is not dyn compatible
  --> src/lib.rs:38:45
   |
38 | pub fn final_price(cents: u64, rules: &[Box<dyn Rule>]) -> u64 {
   |                                             ^^^^^^^^ `Rule` is not dyn compatible
   |
note: for a trait to be dyn compatible it needs to allow building a vtable
      for more information, visit <https://doc.rust-lang.org/reference/items/traits.html#dyn-compatibility>
  --> src/lib.rs:6:38
   |
 3 | pub trait Rule {
   |           ---- this trait is not dyn compatible...
...
 6 |     fn scaled(&self, factor: u64) -> Self;
   |                                      ^^^^ ...because method `scaled` references the `Self` type in its return type
 7 |     /// Writes the rule as a line on the receipt.
 8 |     fn describe<W: fmt::Write>(&self, out: &mut W) -> fmt::Result;
   |        ^^^^^^^^ ...because method `describe` has generic type parameters
   = help: consider moving `scaled` to another trait
   = help: consider moving `describe` to another trait
   = help: the following types implement `Rule`:
             PercentOff
             FixedOff
           consider defining an enum where each variant holds one of these types,
           implementing `Rule` for this new enum and using it instead
   = note: `Rule` may be implemented in other crates; if you want to support your users passing their own types here, you can't refer to a specific type
(three more E0038 errors, at each use of the trait object, trimmed)
```

Both reasons follow from the vtable. `scaled` returns a value of the concrete type, whose size the caller of a `dyn Rule` does not know, so it cannot even reserve space for the result. `describe` is a family of functions, one per writer type, and a vtable built when `PercentOff` was coerced to `dyn Rule` cannot contain an entry for every writer type anyone will ever pass. (The compiler's third suggestion, an enum, is the subject of a later section.)

There are two fixes, and each method wants a different one:

```rust
use std::fmt;

pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
    /// Not in the vtable: callable on concrete types only.
    fn scaled(&self, factor: u64) -> Self
    where
        Self: Sized;
    /// Takes a trait object instead of a type parameter, so it can be in the vtable.
    fn describe(&self, out: &mut dyn fmt::Write) -> fmt::Result;
}

pub struct PercentOff(pub u64);

impl Rule for PercentOff {
    fn apply(&self, cents: u64) -> u64 {
        cents * (100 - self.0) / 100
    }
    fn scaled(&self, factor: u64) -> Self {
        PercentOff((self.0 * factor).min(100))
    }
    fn describe(&self, out: &mut dyn fmt::Write) -> fmt::Result {
        write!(out, "{}% off", self.0)
    }
}

fn main() {
    let promo = PercentOff(10).scaled(2); // fine: the type is known
    let rules: Vec<Box<dyn Rule>> = vec![Box::new(promo)];
    let mut receipt = String::new();
    for rule in &rules {
        rule.describe(&mut receipt).unwrap();
    }
    println!("{receipt}: {}", rules[0].apply(5_000));
    // rules[0].scaled(2); // error: the `scaled` method cannot be invoked on a trait object
}
```

```text
20% off: 4000
```

- **`where Self: Sized` is the escape hatch.** A `dyn Rule` is not `Sized`, so a method with that bound can never be called on one, and the compiler leaves it out of the vtable. The trait stays dyn compatible; the method stays available on every concrete type. The standard library's `Iterator` does this on its adapters (`map`, `filter`, `collect` and the rest all carry `where Self: Sized`), which is how `Box<dyn Iterator>` exists at all.
- **Replace a type parameter with a trait object** when the method must be callable through `dyn`. `&mut dyn fmt::Write` costs one vtable call per write, on a path that formats text anyway.

Decide which kind of trait you are writing before you publish it. The Cargo Book's "SemVer Compatibility" chapter lists adding a trait item that makes a trait no longer object safe (its wording) as a major change: every downstream `dyn Rule` stops compiling, even though nobody called the new method.

## When `dyn` wins

Trait objects are the right tool in five situations:

- **Heterogeneous collections.** A `Vec` holds one type. Rules of different types in one list, middleware layers, the handlers for different event kinds: `Vec<Box<dyn Rule>>`.
- **Extension by code you have not seen.** A plugin point, where other crates or later configuration add types. A generic can only be instantiated with types known when the *caller* is compiled; a `dyn` slot accepts types that did not exist when your crate was built.
- **Cutting compile time and binary size.** When a large function is generic only for convenience, keep a thin generic shell and do the work in one non-generic body. The standard library does it: `std::fs::read` takes `P: AsRef<Path>` and immediately calls an inner `fn inner(path: &Path)`, so the real body is compiled once:

  ```rust
  use std::io;
  use std::path::Path;

  /// Generic at the edge, for callers; one compiled body inside.
  pub fn load_rules(path: impl AsRef<Path>) -> io::Result<Vec<String>> {
      fn inner(path: &Path) -> io::Result<Vec<String>> {
          let text = std::fs::read_to_string(path)?;
          Ok(text.lines().map(str::to_owned).collect())
      }
      inner(path.as_ref())
  }
  ```

  The same move with a trait: take `R: Read` at the edge and pass `&mut dyn Read` inward.
- **Types erased at a public boundary.** A library that returns `Box<dyn Error + Send + Sync>`, or stores a user's callback as `Box<dyn Fn(Event) + Send>`, keeps the concrete type out of its own signature, so its own types do not become generic over every caller's choice.
- **Recursive types.** A type cannot contain itself by value, so an expression tree or a middleware chain whose nodes are of different types needs indirection anyway; `Box<dyn Node>` provides it.

Which pointer holds the trait object is a separate decision, and it is the same decision you make for any value:

| You have | Write | Ownership | Notes |
|---|---|---|---|
| A value to use during one call | `&dyn Rule` (or `&mut dyn Rule`) | Borrowed | No allocation; works for boxed and unboxed values |
| A value to store, one owner | `Box<dyn Rule>` | Owned, unique | One allocation; `'static` unless you write `Box<dyn Rule + 'a>` |
| A value shared by many owners or threads | `Arc<dyn Rule + Send + Sync>` | Shared | Clone is a refcount bump; say `Send + Sync` or the object is neither |

The last row's bounds are the one people forget. A trait object is exactly as `Send` and `Sync` as its type says it is, and `dyn Store` says nothing:

```rust fails
use std::sync::Arc;

pub trait Store {
    fn get(&self, key: &str) -> Option<String>;
}

pub struct Memory;

impl Store for Memory {
    fn get(&self, key: &str) -> Option<String> {
        Some(key.to_uppercase())
    }
}

#[tokio::main]
async fn main() {
    let store: Arc<dyn Store> = Arc::new(Memory);
    let worker = Arc::clone(&store);
    let handle = tokio::spawn(async move { worker.get("sku-1") });
    println!("{:?}", handle.await);
}
```

```text
error: future cannot be sent between threads safely
   --> src/bin/arc_dyn.rs:19:18
    |
 19 |     let handle = tokio::spawn(async move { worker.get("sku-1") });
    |                  ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ future created by async block is not `Send`
    |
    = help: the trait `Sync` is not implemented for `dyn Store`
note: captured value is not `Send`
   --> src/bin/arc_dyn.rs:19:44
    |
 19 |     let handle = tokio::spawn(async move { worker.get("sku-1") });
    |                                            ^^^^^^ has type `Arc<dyn Store>` which is not `Send`
(the note pointing at the `Send` bound on `tokio::spawn`, and a second error for `Send`, trimmed)
```

`Arc<dyn Store + Send + Sync>` compiles; so does declaring the trait as `pub trait Store: Send + Sync`, which puts the bounds on every implementor and every trait object at once. The second is the usual choice for a service trait that only makes sense shared across tasks.

Two smaller facts round out the `dyn` toolkit. `Box<dyn Rule>` means `Box<dyn Rule + 'static>`: a boxed trait object may not borrow anything unless you say for how long, which is why a function that boxes an `impl Rule` it was given needs `impl Rule + 'static`. And a boxed object does not implement its own trait unless you say so. `Box<dyn Iterator>` is an `Iterator` and `Box<dyn Fn()>` is a `Fn()` because the standard library writes forwarding impls for them; for your own trait, one line makes boxed values work everywhere a `Rule` is expected:

```rust
pub trait Rule {
    fn apply(&self, cents: u64) -> u64;
}

impl<R: Rule + ?Sized> Rule for Box<R> {
    fn apply(&self, cents: u64) -> u64 {
        (**self).apply(cents)
    }
}
```

Here is the habit rewritten with those choices: a slice of trait objects for the configured list, `&dyn` for borrowing, `impl Trait` for the iterator in and out.

```rust
/// Rules arrive at run time, from configuration: a list of trait objects.
pub fn final_price(cents: u64, rules: &[Box<dyn Rule>]) -> u64 {
    rules.iter().fold(cents, |price, rule| rule.apply(price))
}

/// Any two rules, boxed or not, without making the caller allocate.
pub fn better_of(cents: u64, a: &dyn Rule, b: &dyn Rule) -> u64 {
    a.apply(cents).min(b.apply(cents))
}

/// Any source of prices in; a lazy iterator out, whose type stays private.
pub fn discounted(
    prices: impl IntoIterator<Item = u64>,
    rules: &[Box<dyn Rule>],
) -> impl Iterator<Item = u64> {
    prices.into_iter().map(move |p| final_price(p, rules))
}
```

`discounted([12_000, 4_000, 450], &rules)` now works with an array, a `Vec`, a range or another iterator chain, and the returned iterator borrows `rules` without a lifetime in sight: the 2024 capture rules supply it. `better_of(4_000, &PercentOff(10), &FixedOff(500))` needs no boxes, and thanks to the forwarding impl `better_of(4_000, &rules[0], &rules[1])` works too.

## The third option: an enum

When the set of types is closed, known when your crate is compiled and changed only by editing your crate, an enum usually beats both a generic and a trait object. The Rust Programming Language says as much in "Using Trait Objects to Abstract over Shared Behavior": an enum is a perfectly good solution when the interchangeable items are a fixed set of types known at compile time, and trait objects are for letting *library users* extend the set.

```rust
/// Every rule the pricing service supports. Adding one is a change to this crate.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    PercentOff(u64),
    FixedOff(u64),
    OverThreshold { threshold: u64, off: u64 },
}

impl Rule {
    pub fn apply(&self, cents: u64) -> u64 {
        match *self {
            Rule::PercentOff(p) => cents * (100 - p.min(100)) / 100,
            Rule::FixedOff(off) => cents.saturating_sub(off),
            Rule::OverThreshold { threshold, off } if cents >= threshold => cents - off,
            Rule::OverThreshold { .. } => cents,
        }
    }
}

pub fn final_price(cents: u64, rules: &[Rule]) -> u64 {
    rules.iter().fold(cents, |price, rule| rule.apply(price))
}
```

What the enum buys: no allocation (each rule is 24 bytes, inline in the `Vec`); `Debug`, `Clone` and `PartialEq` by derive, which a `Box<dyn Rule>` cannot have without extra work; an exhaustive `match`, so adding a variant makes the compiler list every place that must handle it; and the dispatch cost of a generic (0.39 ns per rule in the table above). What it costs: nobody outside the crate can add a rule, and every new rule touches the enum.

This app makes that choice. Submissions are graded either in-process or by a separate grading service, and the two are an enum, not a trait (`crates/core/src/services/grading.rs`):

```rust repo:crates/core/src/services/grading.rs
#[derive(Clone)]
pub enum GradingBackend {
    Local(Grader),
    Remote(RemoteGrader),
}

impl GradingBackend {
    pub async fn run(&self, job: Job) -> Result<Outcome, GradeError> {
        match self {
            GradingBackend::Local(g) => g.run(job).await,
            GradingBackend::Remote(r) => r.run(job).await,
        }
    }
```

The set is closed (both backends live in this workspace) and the methods are `async`. As a trait they would have needed a workaround to be used as `dyn`, since an `async fn` method makes a trait dyn incompatible (the lesson on async traits in the concurrency module covers the options). As an enum, they are a `match`.

## What the community settled on, and where it still argues

The written-down positions agree more than they differ.

- **The Rust API Guidelines**: C-GENERIC, "Functions minimize assumptions about parameters by using generics", with `File::open` taking `AsRef<Path>` as the example, and a list of the costs that includes code size. C-OBJECT, "Traits are object-safe if they may be useful as a trait object" (the old name for dyn compatible), asks you to decide early whether a trait will be used as an object or as a bound, and points to `Iterator`'s `where Self: Sized` methods as the model.
- **The Rust Programming Language**, chapter 18: trait objects cost a run-time lookup and prevent inlining, in exchange for flexibility; enums for closed sets.
- **The standard library's own practice**: generic shells over non-generic bodies (`fs::read`, `fs::write`), `where Self: Sized` on `Iterator`'s adapters, and forwarding impls for `Box<I>`, `&mut I` and friends.
- **Rust essentials**' table of [generics against trait objects](/learn/senior-craft/languages-for-senior-engineers/rust-essentials): static dispatch for known types and hot paths, trait objects for heterogeneous collections, plugin points and compile-time budgets.

Two arguments are live.

**`impl Trait` in argument position.** One camp writes it everywhere it fits, because the signature reads better. The other avoids it in public APIs: callers lose the turbofish, `use<..>` bounds cannot be written next to it, and converting later is a breaking change. This course's position: `impl Trait` for arguments whose type nobody will ever need to name (an iterator of prices, a path, a writer), named generics when the type appears twice, needs a `where` clause, or appears in the return type.

**How much to fight monomorphisation.** Crates that care about build times (and their users) push work into non-generic inner functions and take `&dyn` at internal boundaries; others accept the cost as the price of zero-cost abstractions. Position: write generics where callers benefit, and when `cargo build --timings` or the `cargo llvm-lines` tool shows one generic function copied dozens of times, split it into a thin generic shell and a non-generic body. That is a refactor you can do without changing the public signature.

The resulting policy: generics or `impl Trait` inside a crate; `impl Iterator` and `impl Fn` returned instead of boxes; `dyn` at boundaries where the caller should not be monomorphised (stored plugins, heterogeneous lists, callbacks kept in a struct); an enum when the set is closed. And no function generic over one type: `fn send<C: Client>(c: &C)` with exactly one `Client` in the codebase is indirection without a second user. This app's `AppState` holds concrete services, not `Arc<dyn …>`, because each has one implementation; a trait can arrive the day a second one does.

## When to break the rule

- **A hot inner loop with a trait object in it.** If profiling says the vtable call is the cost (it can be, in a per-element loop like the benchmark above), make the loop generic, or match on an enum, and keep `dyn` above the loop: one dynamic call per batch, not per element.
- **Tests that want a fake.** Making a service generic over its store just so tests can pass a fake is the "generic over one type" smell. Prefer an enum with a test-only variant, or a fake at the network edge, and leave the generic until production has a second implementation. (The services module's lesson on testing covers fakes.)
- **Returning one of several iterator shapes.** `Box<dyn Iterator>` is fine when the shapes really differ and the iterator is not on a hot path; a few nanoseconds per item rarely matter next to the work each item represents.
- **`dyn` for compile time, even where a generic would be faster.** In a large binary, a handler layer that takes `&mut dyn Write` instead of `W: Write` compiles its body once instead of once per writer type. Measure both the build and the run.

## How it fails in production

**Symptom: release builds take several times longer, and the binary grows by megabytes, after a refactor that "only added generics".** Diagnosis: a central function (a repository method, a serialiser, a request handler) became generic over a type with many instantiations, and every function it calls was copied with it. `cargo build --timings` shows the crate's codegen time jump; the `cargo llvm-lines` tool lists the generic functions with the most copies and lines of LLVM IR. Fix: a thin generic shell over a non-generic body (the `fs::read` pattern), or `&dyn` at the boundary of the hot spot. Re-measure; the run time rarely moves.

**Symptom: after upgrading a dependency in a minor release, `Vec<Box<dyn Exporter>>` stops compiling with E0038 in code nobody touched.** Diagnosis: the library added a method with a type parameter, or one returning `Self`, to a public trait, which made it dyn incompatible; downstream code that used the trait as an object broke. Fix, as the library author: add `where Self: Sized` to the new method, yank the release, and publish a fix; the Cargo Book counts this as a major change. As a user: pin the previous version and report it. Library authors can catch it before release with one line in the crate, `fn _assert_dyn_compatible(_: &dyn Exporter) {}`, which stops compiling the moment the trait does.

**Symptom: after migrating to edition 2024, code that compiled yesterday reports E0502 or E0505 at call sites of a function returning `impl Iterator`, with a note about the 2024 capture rules.** Diagnosis: the opaque type now captures the lifetime of a reference argument it does not actually borrow from, and the caller's borrow lasts as long as the returned value. Fix: add `+ use<>` (or list exactly what is captured) to the function's return type, which is what `cargo fix --edition` would have inserted; if it is a public function, note it in the changelog, because callers may have started relying on either behaviour.

## What a reviewer flags

- **`&Box<dyn Trait>` parameters.** Take `&dyn Trait`; clippy's `borrowed_box` finds them.
- **`Box<dyn Iterator>` or `Box<dyn Fn>` as a parameter type** for something used during the call. Take `impl IntoIterator`/`impl Fn`.
- **`Box<dyn Iterator>` returned from a function with one chain.** Return `impl Iterator<Item = …>`.
- **A generic function with one instantiation in the whole codebase**, or a trait with one implementation, added "for testability". Make it concrete until a second implementation exists.
- **A large generic function called with many types.** Split out a non-generic inner function.
- **A public trait with a generic or `Self`-returning method and no decision about `dyn`.** Add `where Self: Sized` or document that the trait is for bounds only.
- **`Arc<dyn Trait>` shared across tasks without `Send + Sync`.** Put the bounds on the object or as supertraits.
- **`Vec<Box<dyn Trait>>` over a closed set of types you own.** An enum is smaller, faster, derives `Debug` and `Clone`, and matches exhaustively.

## Exercises

```exercise
id: dyn-compatible-channels
title: "Fix it: make the alert channel trait work as a trait object"
prompt: |
  `Router` keeps a list of alert channels of different types, some written in other crates, so it
  stores them as `Box<dyn Channel>`. The crate does not compile: `Channel` is not dyn compatible.

  Make it dyn compatible without losing anything callers use. `pages_only` must keep returning the
  concrete channel type when called on one (`Email`, `Chat`). `render` must stay callable through a
  `&dyn Channel`, because `Router::route` and the tests call it that way. The test file contains
  `Pager`, a channel from another crate written against the trait as the team agreed it: your trait
  must accept that `impl` unchanged. Once the trait compiles, the compiler has one more thing to say
  about what a `Box<dyn Channel>` may hold.

  Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::fmt;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Alert {
        pub service: String,
        /// 1 pages someone, 2 is a warning, 3 is for the record.
        pub severity: u8,
        pub text: String,
    }

    /// Somewhere an alert can go. Other crates implement it for their own channels.
    pub trait Channel {
        /// Builds the channel from its configuration line, such as `email ops@example.com 2`.
        fn from_config(line: &str) -> Option<Self>
        where
            Self: Sized;

        fn name(&self) -> String;

        /// Whether this channel wants the alert at all.
        fn accepts(&self, alert: &Alert) -> bool;

        /// Writes the alert the way this channel shows it.
        fn render<W: fmt::Write>(&self, alert: &Alert, out: &mut W) -> fmt::Result;

        /// The same channel, taking only alerts that page someone.
        fn pages_only(&self) -> Self;
    }

    pub struct Email {
        pub to: String,
        pub max_severity: u8,
    }

    impl Channel for Email {
        fn from_config(line: &str) -> Option<Self> {
            let mut words = line.split_whitespace();
            if words.next()? != "email" {
                return None;
            }
            let to = words.next()?.to_string();
            let max_severity = words.next().map_or(Some(3), |w| w.parse().ok())?;
            Some(Email { to, max_severity })
        }

        fn name(&self) -> String {
            format!("email:{}", self.to)
        }

        fn accepts(&self, alert: &Alert) -> bool {
            alert.severity <= self.max_severity
        }

        fn render<W: fmt::Write>(&self, alert: &Alert, out: &mut W) -> fmt::Result {
            write!(
                out,
                "[{}] {}: {}",
                alert.severity, alert.service, alert.text
            )
        }

        fn pages_only(&self) -> Self {
            Email {
                to: self.to.clone(),
                max_severity: 1,
            }
        }
    }

    pub struct Chat {
        pub room: String,
    }

    impl Channel for Chat {
        fn from_config(line: &str) -> Option<Self> {
            let room = line.strip_prefix("chat #")?;
            Some(Chat {
                room: room.trim().to_string(),
            })
        }

        fn name(&self) -> String {
            format!("chat:#{}", self.room)
        }

        fn accepts(&self, _alert: &Alert) -> bool {
            true
        }

        fn render<W: fmt::Write>(&self, alert: &Alert, out: &mut W) -> fmt::Result {
            let icon = if alert.severity == 1 {
                ":rotating_light:"
            } else {
                ":warning:"
            };
            write!(out, "{icon} *{}* {}", alert.service, alert.text)
        }

        fn pages_only(&self) -> Self {
            Chat {
                room: format!("{}-pages", self.room),
            }
        }
    }

    /// Sends each alert to every channel that accepts it.
    #[derive(Default)]
    pub struct Router {
        channels: Vec<Box<dyn Channel>>,
    }

    impl Router {
        pub fn add(&mut self, channel: impl Channel) {
            self.channels.push(Box::new(channel));
        }

        /// One `(channel name, rendered alert)` pair per channel that accepts it, in the order added.
        pub fn route(&self, alert: &Alert) -> Vec<(String, String)> {
            let mut sent = Vec::new();
            for channel in &self.channels {
                if channel.accepts(alert) {
                    let mut text = String::new();
                    channel
                        .render(alert, &mut text)
                        .expect("writing to a String should not fail");
                    sent.push((channel.name(), text));
                }
            }
            sent
        }
    }
test_file:
  rust: |
    use exercise::*;
    use std::fmt;

    fn alert(severity: u8) -> Alert {
        Alert {
            service: "checkout".to_string(),
            severity,
            text: "p99 latency above 2s".to_string(),
        }
    }

    /// A channel from another crate, written against the trait as the team agreed it.
    struct Pager {
        rotation: String,
    }

    impl Channel for Pager {
        fn from_config(line: &str) -> Option<Self> {
            let rotation = line.strip_prefix("pager ")?;
            Some(Pager {
                rotation: rotation.to_string(),
            })
        }

        fn name(&self) -> String {
            format!("pager:{}", self.rotation)
        }

        fn accepts(&self, alert: &Alert) -> bool {
            alert.severity == 1
        }

        fn render(&self, alert: &Alert, out: &mut dyn fmt::Write) -> fmt::Result {
            write!(out, "PAGE {}", alert.service)
        }

        fn pages_only(&self) -> Self {
            Pager {
                rotation: self.rotation.clone(),
            }
        }
    }

    fn router() -> Router {
        let mut router = Router::default();
        router.add(Email::from_config("email ops@example.com 2").expect("a valid email line"));
        router.add(Chat::from_config("chat #incidents").expect("a valid chat line"));
        router
    }

    #[test]
    fn a_page_reaches_every_channel_in_order() {
        let sent = router().route(&alert(1));
        assert_eq!(
            sent,
            vec![
                (
                    "email:ops@example.com".to_string(),
                    "[1] checkout: p99 latency above 2s".to_string()
                ),
                (
                    "chat:#incidents".to_string(),
                    ":rotating_light: *checkout* p99 latency above 2s".to_string()
                ),
            ]
        );
    }

    #[test]
    fn a_channel_can_decline_an_alert() {
        let sent = router().route(&alert(3));
        let names: Vec<&str> = sent.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["chat:#incidents"],
            "the email channel takes severities 1 and 2 only"
        );
    }

    #[test]
    fn another_crates_channel_plugs_into_the_router() {
        let mut router = router();
        router.add(Pager::from_config("pager payments").expect("a valid pager line"));
        let sent = router.route(&alert(1));
        assert_eq!(
            sent.last(),
            Some(&("pager:payments".to_string(), "PAGE checkout".to_string()))
        );
        assert_eq!(
            router.route(&alert(2)).len(),
            2,
            "the pager takes pages only"
        );
    }

    #[test]
    fn a_channel_renders_through_a_trait_object() {
        let chat = Chat::from_config("chat #ops").expect("a valid chat line");
        let channel: &dyn Channel = &chat;
        let mut out = String::new();
        channel.render(&alert(2), &mut out).unwrap();
        assert_eq!(out, ":warning: *checkout* p99 latency above 2s");
    }

    #[test]
    fn pages_only_keeps_the_concrete_type() {
        let email: Email = Email::from_config("email ops@example.com")
            .expect("a valid email line")
            .pages_only();
        assert_eq!(email.max_severity, 1);
        assert!(
            !email.accepts(&alert(2)),
            "a pages-only email declines warnings"
        );
    }

    #[test]
    fn bad_configuration_lines_build_nothing() {
        assert!(
            Email::from_config("email").is_none(),
            "an address is required"
        );
        assert!(Email::from_config("email ops@example.com loud").is_none());
        assert!(
            Chat::from_config("chat incidents").is_none(),
            "a room starts with #"
        );
    }
hints:
  - "Read the E0038 note: it names each method that stops a vtable from being built, and says why."
  - "A method that returns `Self` cannot be called through `dyn`, but it can be excluded from the vtable and kept for concrete types: that is what `where Self: Sized` on `from_config` already does."
  - "A method with a type parameter would need one vtable entry per writer type. Take the writer as a trait object instead: compare with `Pager::render` in the test file."
  - "`Box<dyn Channel>` means `Box<dyn Channel + 'static>`, so `add` can only box channels that borrow nothing: say so in its parameter type."
time_limit_ms: 3000
```

```exercise
id: dispatch-on-purpose
title: "Make it idiomatic: keep dyn where the rules are open, and only there"
prompt: |
  This pricing module is the lesson's opening habit, and every test passes. The reviewer's comments:

  - `better_of` makes callers box a rule just to lend it. Take `&dyn Rule`. The tests pass boxed
    rules (`&Box<dyn Rule>`), so make a boxed rule usable wherever a rule is: implement `Rule` for
    `Box<R>` the way the standard library does for `Iterator` and `Fn`.
  - `final_price` and `discounted` take `&Vec<…>` where a slice will do.
  - `discounted` takes and returns `Box<dyn Iterator>`. Take `impl IntoIterator<Item = u64>` and
    return `impl Iterator<Item = u64>`. It must stay lazy: pricing the first item reads only the
    first price. (The tests still box their iterators: a boxed iterator is itself an iterator, so
    they keep compiling.)
  - The list of configured rules stays a list of trait objects: the promotions crate adds its own
    rule types, as the tests do with `OverThreshold`.

  Done when the tests still pass, clippy is quiet, and the file has no `Box<dyn Iterator…>` and no
  `&Vec<…>` parameter.
languages: [rust]
starter:
  rust: |
    /// A pricing rule. Rules come from the pricing team's configuration, and the
    /// promotions crate adds its own.
    pub trait Rule {
        fn apply(&self, cents: u64) -> u64;
    }

    pub struct PercentOff(pub u64);
    pub struct FixedOff(pub u64);

    impl Rule for PercentOff {
        fn apply(&self, cents: u64) -> u64 {
            cents * (100 - self.0.min(100)) / 100
        }
    }

    impl Rule for FixedOff {
        fn apply(&self, cents: u64) -> u64 {
            cents.saturating_sub(self.0)
        }
    }

    /// Applies every rule in order.
    pub fn final_price(cents: u64, rules: &Vec<Box<dyn Rule>>) -> u64 {
        let mut price = cents;
        for rule in rules {
            price = rule.apply(price);
        }
        price
    }

    /// The lower of two prices, for "whichever saves you more" offers.
    pub fn better_of(cents: u64, a: &Box<dyn Rule>, b: &Box<dyn Rule>) -> u64 {
        a.apply(cents).min(b.apply(cents))
    }

    /// The final price of each item, computed as the caller pulls them.
    pub fn discounted<'a>(
        prices: Box<dyn Iterator<Item = u64> + 'a>,
        rules: &'a Vec<Box<dyn Rule>>,
    ) -> Box<dyn Iterator<Item = u64> + 'a> {
        Box::new(prices.map(move |p| final_price(p, rules)))
    }
test_file:
  rust: |
    use exercise::*;
    use std::cell::Cell;

    /// A rule from the promotions crate: a discount above a threshold.
    struct OverThreshold {
        threshold: u64,
        off: u64,
    }

    impl Rule for OverThreshold {
        fn apply(&self, cents: u64) -> u64 {
            if cents >= self.threshold {
                cents - self.off
            } else {
                cents
            }
        }
    }

    fn configured() -> Vec<Box<dyn Rule>> {
        vec![
            Box::new(PercentOff(10)),
            Box::new(OverThreshold {
                threshold: 5_000,
                off: 1_000,
            }),
            Box::new(FixedOff(250)),
        ]
    }

    #[test]
    fn rules_apply_in_order() {
        // 12_000 -> 10% off -> 10_800 -> over 5_000 -> 9_800 -> 250 off -> 9_550
        assert_eq!(final_price(12_000, &configured()), 9_550);
    }

    #[test]
    fn no_rules_means_full_price() {
        assert_eq!(final_price(4_200, &Vec::new()), 4_200);
    }

    #[test]
    fn better_of_picks_the_bigger_saving() {
        let ten: Box<dyn Rule> = Box::new(PercentOff(10));
        let five_off: Box<dyn Rule> = Box::new(FixedOff(500));
        assert_eq!(
            better_of(4_000, &ten, &five_off),
            3_500,
            "500 off beats 10% of 4,000"
        );
        assert_eq!(
            better_of(9_000, &ten, &five_off),
            8_100,
            "10% off beats 500 off 9,000"
        );
    }

    #[test]
    fn discounted_prices_every_item() {
        let rules = configured();
        let basket = vec![12_000, 3_000, 100];
        let prices: Vec<u64> = discounted(Box::new(basket.into_iter()), &rules).collect();
        assert_eq!(prices, vec![9_550, 2_450, 0]);
    }

    #[test]
    fn discounted_is_lazy() {
        let rules = configured();
        let pulled = Cell::new(0);
        let prices = [12_000, 3_000, 100, 7_000]
            .into_iter()
            .inspect(|_| pulled.set(pulled.get() + 1));
        let mut out = discounted(Box::new(prices), &rules);
        assert_eq!(out.next(), Some(9_550));
        assert_eq!(
            pulled.get(),
            1,
            "pricing the first item should read only the first price"
        );
    }
forbid:
  - pattern: 'Box\s*<\s*dyn\s+[\w:]*Iterator'
    message: "Take `impl IntoIterator<Item = u64>` and return `impl Iterator<Item = u64>`: no allocation, and the optimiser sees through the call."
  - pattern: '&\s*(?:''\w+\s+)?(?:mut\s+)?Vec\s*<'
    message: "A function that only reads a list should take a slice, `&[T]`: callers with a `Vec`, an array or part of either can all pass one."
hints:
  - "Clippy's `borrowed_box` already shows the new signature for `better_of`. When the tests then fail to compile because `Box<dyn Rule>` does not implement `Rule`, that is the forwarding impl's job."
  - "`impl<R: Rule + ?Sized> Rule for Box<R>`: `?Sized` lets `R` be `dyn Rule` itself. The body calls `(**self).apply(cents)`."
  - "In edition 2024, `-> impl Iterator<Item = u64>` captures the lifetime of `rules` without a `'a`. Use `prices.into_iter().map(move |p| ...)`."
time_limit_ms: 3000
```

## Senior signals

- You can say what `rule.apply()` compiles to in each case: a copy per type with the call inlined, or a load from the vtable at a fixed offset and an indirect jump.
- You know the measured costs, and that the lost inlining, not the indirect call, is most of `dyn`'s run-time price, and that both are usually smaller than monomorphisation's cost in build time and binary size.
- You read `impl Trait` in argument position as an anonymous generic and in return position as a type the function chooses, and you know what each loses.
- You know the 2024 capture rule, can read the "may capture more lifetimes than intended" note, and fix it with `use<..>`.
- You can list why a trait is not dyn compatible from the vtable's point of view, and you fix each method with the right tool: `where Self: Sized` or a trait-object parameter.
- You pick among generic, `dyn` and enum by asking who adds new types, and you choose `&dyn`, `Box<dyn>` or `Arc<dyn … + Send + Sync>` by ownership.
- You do not introduce a generic or a trait for a single implementation.

## Check yourself

```quiz
- q: |-
    On x86-64, what does this print?

    ```rust
    use std::mem::size_of;

    trait Rule {
        fn apply(&self, cents: u64) -> u64;
        fn name(&self) -> &'static str;
    }

    fn main() {
        println!("{} {}", size_of::<&dyn Rule>(), size_of::<Box<dyn Rule>>());
    }
    ```
  options: ["`8 16`, because only an owning box needs the vtable pointer", "`24 24`, because the vtable grows with the trait's two methods", "`8 8`, because both are single pointers to the value", "`16 16`, because each carries a data pointer and a vtable pointer"]
  answer: 3
  explanation: >-
    A pointer to a trait object is a fat pointer: the address of the value plus the address of the vtable for that (type, trait) pair. Both &dyn and Box<dyn> carry both, so both are 16 bytes, as Rc<dyn> and Arc<dyn> are. The number of methods changes the size of the vtable, which is a static table shared by every pointer to that type, not the size of the pointer. A plain &T to a sized type is 8 bytes.
- q: |-
    Does this compile?

    ```rust
    pub struct Row(pub u64);

    pub trait Exporter {
        fn export(&self, rows: &[Row]) -> usize;
        fn export_all<I: IntoIterator<Item = Row>>(&self, rows: I) -> usize
        where
            Self: Sized,
        {
            self.export(&rows.into_iter().collect::<Vec<_>>())
        }
    }

    pub fn run(exporters: &[Box<dyn Exporter>], rows: &[Row]) -> usize {
        exporters.iter().map(|e| e.export(rows)).sum()
    }
    ```
  options: ["No: `where Self: Sized` is not allowed on a provided method", "Yes: the `Self: Sized` method is left out of the vtable", "Yes, but calling `export_all` on a `Box<dyn Exporter>` panics", "No: a trait with a generic method is never dyn compatible"]
  answer: 1
  explanation: >-
    A method bounded by where Self: Sized can never be called on a dyn Exporter (which is unsized), so the compiler leaves it out of the vtable and the trait stays dyn compatible. That is the Reference's "explicitly non-dispatchable" case and how Iterator keeps its generic adapters. Calling export_all through the box is a compile error, not a run-time panic; export, which has no type parameters, is dispatched normally.
- q: |-
    In edition 2024, what happens when you build this?

    ```rust fails
    pub struct Post {
        pub tags: Vec<String>,
    }

    pub fn upper_tags(post: &Post) -> impl Iterator<Item = String> {
        let tags: Vec<String> = post.tags.iter().map(|t| t.to_uppercase()).collect();
        tags.into_iter()
    }

    pub fn demo(mut post: Post) -> Vec<String> {
        let tags = upper_tags(&post);
        post.tags.clear();
        tags.collect()
    }
    ```
  options: ["It fails: the returned type captures the lifetime of `&post`", "It fails: `impl Iterator` cannot be returned from a free function", "It compiles, but `collect` returns an empty `Vec`", "It compiles: the iterator owns a `Vec` and borrows nothing"]
  answer: 0
  explanation: >-
    In the 2024 edition a return-position impl Trait captures every in-scope generic parameter, including the anonymous lifetime of post, whether or not the hidden type uses it. So the shared borrow of post lasts as long as tags, and post.tags.clear() is rejected with E0502 and a note about the 2024 capture rules. Adding + use<> to the return type says the hidden type borrows nothing, and the code compiles, as it would have under edition 2021.
- q: |-
    Which signature would a reviewer ask you to change first?

    ```rust
    pub struct Item(pub u64);
    pub struct Order(pub u64);
    pub struct Alert;
    pub trait Channel {}

    pub fn total(items: &[Item]) -> u64 { todo!() }
    pub fn notify(channel: &Box<dyn Channel>, alert: &Alert) { todo!() }
    pub fn import(lines: impl IntoIterator<Item = String>) -> Vec<Order> { todo!() }
    pub fn open_orders(orders: &[Order]) -> impl Iterator<Item = &Order> { orders.iter() }
    ```
  options: ["`import`, which should take `&[String]` instead", "`notify`, which should take `&dyn Channel`", "`open_orders`, which should return `Box<dyn Iterator>`", "`total`, which should take `impl IntoIterator<Item = Item>`"]
  answer: 1
  explanation: >-
    A &Box<dyn Channel> parameter forces every caller to box a channel just to lend it; &dyn Channel accepts boxed and unboxed values alike, and clippy's borrowed_box flags the original. A slice is a fine parameter for a function that needs a slice, an impl IntoIterator parameter accepts more than &[String] would, and returning impl Iterator is the idiom that a box would make slower.
- q: >-
    A crate supports exactly three payment providers, all implemented in the crate, each with `async fn charge` and `async fn refund`. The service holds whichever one the configuration selects. Which representation fits best?
  options: ["An enum with one variant per provider, matched in each method", "An `Arc<dyn Provider + Send + Sync>` shared by every handler", "A generic `Service<P: Provider>`, so each provider is inlined", "A `Box<dyn Provider>`, since the choice is made at run time"]
  answer: 0
  explanation: >-
    The set is closed and owned by the crate, so an enum gives exhaustive matching, no allocation and derives, and async methods are just match arms (this app's GradingBackend is the same shape). A trait with async fn methods is not dyn compatible, so both dyn options need a workaround first. A generic service is monomorphised per provider but still has to be chosen at run time, which pushes the choice back into an enum or a box one level up.
- q: >-
    A release build has grown from 4 to 11 minutes. The `cargo llvm-lines` tool shows 240 copies of a 300-line `fn render<W: Write>(out: &mut W, page: &Page)`. What is the first change to try?
  options: ["Move the body into a non-generic `inner(&mut dyn Write, &Page)`", "Lower the release profile to `opt-level = 1` everywhere", "Mark `render` with `#[inline(always)]` so copies are merged", "Replace every caller's writer with a `Vec<u8>` and copy afterwards"]
  answer: 0
  explanation: >-
    A thin generic shell that calls a non-generic body compiles the 300 lines once instead of 240 times, keeps the public signature, and costs one vtable call per write on a path that formats text anyway. This is the standard library's own pattern in fs::read. Forcing inlining multiplies the copies; lowering opt-level slows the program everywhere; rewriting callers is a larger change for the same effect.
```
