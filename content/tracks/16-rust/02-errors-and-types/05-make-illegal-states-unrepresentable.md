---
slug: make-illegal-states-unrepresentable
title: "Make illegal states unrepresentable: enums, newtypes, parsing and typestate"
description: Turn run-time checks into types the way experienced Rust engineers do, with enums whose variants carry their own data, newtypes, parse-don't-validate constructors and typestate builders, and know from a concrete rule where the extra types stop paying for themselves.
minutes: 45
difficulty: medium
tags: [rust, types, enums, newtypes, typestate, api-design, languages]
---
A Python order model that has shipped for years:

```python
@dataclass
class Order:
    id: int
    status: str                 # "pending" | "paid" | "shipped" | "cancelled"
    is_paid: bool = False
    paid_at: datetime | None = None
    tracking: str | None = None
    cancel_reason: str | None = None
```

Its invariants live in functions called "everywhere it matters": `assert_shippable(order)`, `validate_order(order)`, a check at the top of each view. Ported to Rust in the first month, the dataclass becomes a struct with the same fields, and the methods carry the rules:

```rust
#[derive(Debug)]
pub struct Order {
    pub id: u64,
    pub status: String, // "pending" | "paid" | "shipped" | "cancelled"
    pub is_paid: bool,
    pub paid_at: Option<u64>,
    pub tracking: Option<String>,
    pub cancel_reason: Option<String>,
}
```

```rust
    pub fn pay(&mut self, at: u64) {
        self.status = "paid".to_string();
        self.is_paid = true;
        self.paid_at = Some(at);
    }

    pub fn cancel(&mut self, reason: &str) -> Result<(), String> {
        if self.status == "shipped" {
            return Err(format!("order {} has shipped", self.id));
        }
        self.status = "cancelled".to_string();
        self.cancel_reason = Some(reason.to_string());
        Ok(())
    }

    pub fn ship(&mut self, tracking: &str) -> Result<(), String> {
        if !self.is_paid {
            return Err(format!("order {} is not paid", self.id));
        }
        self.status = "shipped".to_string();
        self.tracking = Some(tracking.to_string());
        Ok(())
    }
```

Pay, cancel, then ship:

```text
Ok(())
Order {
    id: 42,
    status: "shipped",
    is_paid: true,
    paid_at: Some(
        1765000000,
    ),
    tracking: Some(
        "1Z999",
    ),
    cancel_reason: Some(
        "customer asked",
    ),
}
```

A cancelled order went to the warehouse, and the record now claims it both shipped and was cancelled. Every method was locally reasonable: `ship` checked payment, `cancel` checked shipping. The bug is in the type, which can hold states nobody meant. Count them: even if `status` only ever held its four intended strings, four statuses times two values each of `is_paid`, `paid_at`, `tracking` and `cancel_reason` is 64 representable combinations, of which five mean something (pending; paid; shipped; cancelled before payment; cancelled after it). The other 59 are what every check in every method is defending against, and each new method is one more place to forget one.

A reviewer's comments:

1. **`status: String` is an enum the compiler cannot see.** A typo (`"shiped"`) compiles, and nothing lists the statuses a `match` must handle.
2. **`is_paid` duplicates `paid_at.is_some()`.** Two sources of truth for one fact; this bug is them disagreeing with `status`.
3. **The optional fields are optional for the wrong reason.** `tracking` is not "sometimes present"; it is always present when shipped and meaningless otherwise.
4. **The checks are scattered.** The rule "only a paid, uncancelled order ships" is spread over three methods and enforced by none.

This lesson replaces each of those with a type, in the order you reach for them: enums whose variants carry their own data, newtypes, parsing instead of validating, named alternatives instead of booleans, and typestate. Then it says where to stop. The idea has a name and a source. Yaron Minsky's "Effective ML Revisited" ([Jane Street, 2011](https://blog.janestreet.com/effective-ml-revisited/)) gives "make illegal states unrepresentable" as a rule, illustrated with exactly this refactor: a connection record full of optional fields, replaced by a variant per state carrying that state's data.

## Enums whose variants carry exactly their data

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum OrderState {
    Pending,
    Paid {
        paid_at: u64,
    },
    Shipped {
        paid_at: u64,
        tracking: String,
    },
    Cancelled {
        reason: String,
        refund_of: Option<u64>,
    },
}
```

```rust
    pub fn ship(&mut self, tracking: &str) -> Result<(), TransitionError> {
        let OrderState::Paid { paid_at } = self.state else {
            return Err(self.refuse("ship"));
        };
        self.state = OrderState::Shipped {
            paid_at,
            tracking: tracking.to_string(),
        };
        Ok(())
    }

    pub fn cancel(&mut self, reason: &str) -> Result<(), TransitionError> {
        let refund_of = match self.state {
            OrderState::Pending => None,
            OrderState::Paid { paid_at } => Some(paid_at),
            OrderState::Shipped { .. } | OrderState::Cancelled { .. } => {
                return Err(self.refuse("cancel"));
            }
        };
        self.state = OrderState::Cancelled {
            reason: reason.to_string(),
            refund_of,
        };
        Ok(())
    }
```

```text
refused: cannot ship an order that is cancelled
order 42: Cancelled { reason: "customer asked", refund_of: Some(1765000000) }
```

The same sequence, step by step, in both models:

| Step | Flags struct after the step | Enum after the step |
|---|---|---|
| `new(42)` | `"pending"`, `is_paid: false`, every `Option` `None` | `Pending` |
| `pay(1765000000)` | `"paid"`, `is_paid: true`, `paid_at: Some(..)` | `Paid { paid_at }` |
| `cancel("customer asked")` | `"cancelled"`, `cancel_reason: Some(..)`; `is_paid` and `paid_at` untouched | `Cancelled { reason, refund_of: Some(paid_at) }`: the payment moves into the variant as the thing to refund |
| `ship("1Z999")` | checks `is_paid`, which is still `true`: `"shipped"`, `tracking: Some(..)`, and the cancel reason stays | the `let ... else` pattern needs `Paid`, finds `Cancelled`: `Err`, state unchanged |

The same sequence now refuses. Nothing was added to `ship`; it lost its `is_paid` check and gained a pattern. `let OrderState::Paid { paid_at } = self.state else` is the whole precondition: the only way to obtain a `paid_at` to put in `Shipped` is to be in `Paid`. A shipped order with a cancel reason cannot be written down, because no variant has both fields. The representable states went from 64 to the five that mean something (`refund_of` keeps the two kinds of cancellation apart), and an `Option` inside a variant is now an honest one: "the payment to refund, if there was one".

The mechanism is a tagged union. The enum stores a discriminant and enough room for its largest variant, and the compiler only lets you read a variant's fields inside a pattern that has checked the tag. It is also smaller: on rustc 1.98.1 (x86-64, the course's Ryzen 9 9950X3D under WSL2) the flags struct measured 104 bytes and the struct holding `id` and `OrderState` 48, because the variants' fields share storage instead of each `Option` reserving its own.

The database row is still the flags struct, one nullable column per optional field. That is where the parsing belongs: a `TryFrom<OrderRow> for Order` in the repository turns a row into a state or into an error ("shipped order 42 has no tracking number") once, at the edge, and a `CHECK` constraint in the schema keeps writers honest. Everything past the repository works with `OrderState`.

## Exhaustive `match` is the payoff, and `_` throws it away

Six months later someone adds returns:

```rust fails
    Returned {
        paid_at: u64,
        returned_at: u64,
    },
```

```text
error[E0004]: non-exhaustive patterns: `&OrderState::Returned { .. }` not covered
  --> src/main.rs:24:15
   |
24 |         match self {
   |               ^^^^ pattern `&OrderState::Returned { .. }` not covered
   |
note: `OrderState` defined here
  --> src/main.rs:3:10
   |
 3 | pub enum OrderState {
   |          ^^^^^^^^^^
...
16 |     Returned {
   |     -------- not covered
   = note: the matched value is of type `&OrderState`
```

(Abridged: the compiler also suggests the missing arm.) Every `match` without a wildcard is a to-do list the compiler hands to whoever adds the variant. Rust guarantees exhaustiveness for every `match`; the guarantee is only as useful as your arms are specific. This one compiles happily with `Returned` added:

```rust
fn counts_as_revenue(state: &OrderState) -> bool {
    match state {
        OrderState::Pending | OrderState::Cancelled { .. } => false,
        _ => true,
    }
}
```

```text
returned order counts as revenue: true
```

A returned order is now revenue, and nothing said so. `_` means "every variant, including the ones that do not exist yet". clippy's `wildcard_enum_match_arm` (restriction) and `match_wildcard_for_single_variants` (pedantic) flag such arms. Note the trap in clippy's own defaults: on this function the default `match_like_matches_macro` (style) suggests `!matches!(state, OrderState::Pending | OrderState::Cancelled { .. })`, which has the same blindness, because `matches!` is a match with a `_ => false` arm. For a question whose answer must be decided per state ("is it revenue?", "may it be shipped?"), list every variant; the exhaustive version of this function drew no clippy warning at all. A wildcard is right when the question really is about a few variants and every future one should get the default, and for a library's `#[non_exhaustive]` enum, where the compiler requires it (the lesson on [`thiserror`](/learn/rust/errors-and-types/library-errors-with-thiserror) covers that trade).

## Newtypes: identifiers and units that cannot be swapped

```rust fails
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UserId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OrderId(pub u64);

pub fn refund(order: OrderId, requested_by: UserId) {
    println!("refunding {order:?} for {requested_by:?}");
}

fn main() {
    let user = UserId(7);
    let order = OrderId(42);
    refund(user, order);
}
```

```text
error[E0308]: arguments to this function are incorrect
  --> src/main.rs:15:5
   |
15 |     refund(user, order);
   |     ^^^^^^ ----  ----- expected `UserId`, found `OrderId`
   |            |
   |            expected `OrderId`, found `UserId`
   |
note: function defined here
  --> src/main.rs:8:8
   |
 8 | pub fn refund(order: OrderId, requested_by: UserId) {
   |        ^^^^^^
help: swap these arguments
```

(Trimmed after the compiler's suggestion.) With two `u64` parameters the call compiles and refunds order 7 on behalf of user 42. The Rust API Guidelines' C-NEWTYPE ("Newtypes provide static distinctions") makes the same point with `Miles` and `Kilometers`, and C-CUSTOM-TYPE calls newtypes "a no-cost way to wrap existing types with a distinguished name". No-cost is literal: `UserId` measured 8 bytes, like `u64`, and the wrapper disappears in compiled code.

The cost is in the source. Each newtype needs its derives (an identifier wants `Debug, Clone, Copy, PartialEq, Eq, Hash` and usually `PartialOrd, Ord`), a `Display` if it appears in messages, and conversions at the edges (`From<u64>`, or `.0`). serde_json already writes a tuple newtype as its inner value (`UserId(7)` serialises as `7`); `#[serde(transparent)]` gives a single-field struct with a named field the same representation. There is a second reason newtypes exist: the orphan rule forbids implementing a foreign trait for a foreign type, so `impl IntoResponse for AppError` in this app's HTTP crate needed `ApiError(pub AppError)` ([Rust essentials](/learn/senior-craft/languages-for-senior-engineers/rust-essentials)).

Where to stop: newtype identifiers that cross module boundaries, quantities with units (cents, milliseconds, bytes) and values with an invariant (next section). Do not newtype every `String` field of a DTO that is parsed once and read once; there the derive and conversion noise buys nothing.

## Parse, don't validate

Alexis King's essay "Parse, don't validate" ([2019](https://lexi-lambda.github.io/blog/2019/11/05/parse-don-t-validate/)) gives the distinction that turns a newtype from a label into a guarantee: a validator checks its input and returns nothing useful, so every later function must trust or re-check; a parser is "a function that consumes less-structured input and produces more-structured output", so the result itself carries the proof. Its practical advice includes pushing "the burden of proof upward as far as possible, but no further", to the edge where data enters.

In Rust the parser is a constructor that can fail, `FromStr` or `TryFrom`, on a type whose fields are private:

```rust
/// A lowercased address with one `@`, a non-empty local part and a dotted
/// domain. Outside this module, `parse` and `TryFrom` are the only ways
/// to make one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Email {
    address: String,
    at: usize,
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("not an email address: {0:?}")]
pub struct InvalidEmail(pub String);

impl FromStr for Email {
    type Err = InvalidEmail;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidEmail(raw.to_string());
        let address = raw.trim().to_lowercase();
        let at = address.find('@').ok_or_else(invalid)?;
        let (local, domain) = (&address[..at], &address[at + 1..]);
        let dotted = domain.split('.').count() > 1 && !domain.split('.').any(str::is_empty);
        if local.is_empty() || domain.contains('@') || !dotted {
            return Err(invalid());
        }
        Ok(Email { address, at })
    }
}
```

```rust
impl Email {
    pub fn as_str(&self) -> &str {
        &self.address
    }

    /// Cannot fail: parsing found the `@` and kept its position.
    pub fn domain(&self) -> &str {
        &self.address[self.at + 1..]
    }
}
```

```rust
/// Downstream code takes the parsed type and never checks again.
fn same_organisation(a: &Email, b: &Email) -> bool {
    a.domain() == b.domain()
}
```

Three details carry the idea. The parser keeps what it learned: `at` is stored, so `domain()` returns `&str`, not `Option<&str>`, and there is no "what if there is no `@`" branch left anywhere. The normalisation (trim, lowercase) happens inside the parser, so two code paths cannot normalise differently. And the privacy boundary is the **module**: code outside `mod email` that tries to build one is rejected,

```rust fails
    let forged = Email {
        address: "no-at-sign".to_string(),
        at: 0,
    };
```

```text
error[E0451]: fields `address` and `at` of struct `Email` are private
  --> src/main.rs:74:9
   |
73 |     let forged = Email {
   |                  ----- in this type
74 |         address: "no-at-sign".to_string(),
   |         ^^^^^^^ private field
75 |         at: 0,
   |         ^^ private field
```

but code in the same module could, which is why a parsed type lives in a small module of its own (or its own file). C-VALIDATE ("Functions validate their arguments") lists static enforcement first among its options, with an `Ascii` wrapper around `u8` as the example, and C-STRUCT-PRIVATE asks for private fields; this pattern is both.

serde is where it leaks. `#[derive(Deserialize)]` builds the struct field by field and never calls your parser. `#[serde(try_from = "String")]` routes deserialisation through `TryFrom<String>`, so a request body cannot smuggle in an invalid `Email`; a derived newtype accepts anything:

```text
ada@example.com true
Err(InvalidEmail("ada@"))
Err(Error("not an email address: \"no-at-sign\"", line: 0, column: 0))
Ok("no-at-sign")
```

The third line is `Email` via serde; the fourth is a `#[derive(Deserialize)] struct LooseEmail(String)` given the same JSON.

The standard library is built this way. `String` is `Vec<u8>` parsed as UTF-8 (`String::from_utf8` returns a `Result`), so no `&str` method re-checks encoding. `IpAddr` and `SocketAddr` implement `FromStr`. `NonZero<T>` (generic since Rust 1.79; `NonZeroU32` and friends are older) is a parsed integer: `NonZero::new` returns an `Option`, and the invariant pays rent, since `Option<NonZero<u32>>` measured 4 bytes against 8 for `Option<u32>` (the zero bit pattern is free to mean `None`, a guarantee the type's documentation makes). There is no `NonEmpty` collection in std, but `<[T]>::split_first` is the Rust analogue of the `nonEmpty` parser in King's essay: it turns a slice into `Option<(&T, &[T])>`, and a function that takes `(&T, &[T])`, or a `struct NonEmpty<T> { first: T, rest: Vec<T> }`, cannot be handed an empty list.

This app shows both habits side by side in `crates/core/src/services/interviews.rs`. `StartInterview` deserialises `kind: InterviewKind` and `assistant_mode: AssistantMode` as enums, so an unknown kind is rejected at the request boundary. Next to them, `difficulty: Option<String>` is matched later in `pick_problem`, with `_ => None`: a request with `"difficulty": "hrad"` silently gets a problem of any difficulty. The interview row's `status: String` is compared with `"active"` and `"grading"` in the service and in `routes/interviews.rs`. A reviewer would ask for a `Difficulty` field parsed by serde, and an `InterviewStatus` enum parsed from the column.

## Boolean blindness and the `Option<bool>` smell

```rust
// Before: export(&orders, false, true). Which bool is which?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancelled {
    Include,
    Exclude,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    None,
    Gzip,
}

pub fn export(orders: &[u64], cancelled: Cancelled, compression: Compression) -> String {
    format!(
        "{} orders, {cancelled:?} cancelled, {compression:?}",
        orders.len()
    )
}

/// Before: `marketing: Option<bool>`, where `None` meant "never asked".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketingConsent {
    NotAsked,
    Granted { at: u64 },
    Refused { at: u64 },
}

fn main() {
    println!(
        "{}",
        export(&[1, 2, 3], Cancelled::Exclude, Compression::Gzip)
    );
    let consent = MarketingConsent::Granted { at: 1_765_000_000 };
    println!("{consent:?}");
}
```

```text
3 orders, Exclude cancelled, Gzip
Granted { at: 1765000000 }
```

Robert Harper's "Boolean Blindness" ([2011](https://existentialtype.wordpress.com/2011/03/15/boolean-blindness/)) names the problem: a boolean carries no information beyond its value, so the meaning of `true` lives only in the programmer's head and has to be reconstructed at every use. At a call site that is `export(&orders, false, true)`; two swapped literals compile. The API Guidelines' C-CUSTOM-TYPE ("Arguments convey meaning through types, not `bool` or `Option`") prefers `Widget::new(Small, Round)` to `Widget::new(true, false)`, and adds the second benefit: an enum can grow a third option without changing every signature. This app's `AssistantMode { Solo, Assisted }` is that choice made where `assisted: bool` would have compiled.

`Option<bool>` is the same smell with a third state nobody named: is `None` "not asked", "unknown", or "not applicable"? Write the enum, and give each state its data, as `MarketingConsent` keeps the time of the answer that the `bool` version had nowhere to put.

The lints help only at the extremes. clippy's `fn_params_excessive_bools` and `struct_excessive_bools` (pedantic) fire above three booleans by default, so `export` with two passes. `option_option` (pedantic) flags `Option<Option<T>>`, but by default skips public items (its `avoid-breaking-exported-api` setting). No lint flags `Option<bool>`. This one is review.

## Typestate: methods that exist only in the right state

An enum moves the check to run time, but makes it impossible to forget. Typestate moves it to compile time: the state is a type parameter, and a method is defined only for the states where it is valid.

```rust
/// Marker: no recipient yet. Zero-sized.
pub struct Missing;
/// The recipient, once given.
pub struct To(String);

#[derive(Debug)]
pub struct Invoice {
    pub to: String,
    pub lines: Vec<(String, u64)>,
}

pub struct InvoiceBuilder<R> {
    to: R,
    lines: Vec<(String, u64)>,
}
```

```rust
impl<R> InvoiceBuilder<R> {
    pub fn line(mut self, item: &str, cents: u64) -> Self {
        self.lines.push((item.to_string(), cents));
        self
    }

    pub fn to(self, address: &str) -> InvoiceBuilder<To> {
        InvoiceBuilder {
            to: To(address.to_string()),
            lines: self.lines,
        }
    }
}

impl InvoiceBuilder<To> {
    pub fn build(self) -> Invoice {
        Invoice {
            to: self.to.0,
            lines: self.lines,
        }
    }
}
```

```rust fails
    let invoice = InvoiceBuilder::new()
        .line("Pro plan, December", 1200)
        .build();
```

```text
error[E0599]: no method named `build` found for struct `InvoiceBuilder<Missing>` in the current scope
  --> src/main.rs:60:10
   |
14 |   pub struct InvoiceBuilder<R> {
   |   ---------------------------- method `build` not found for this struct
...
60 | |         .build();
   | |         -^^^^^ method not found in `InvoiceBuilder<Missing>`
   |
   = note: the method was found for `InvoiceBuilder<To>`
```

(Trimmed to the lines that matter.) Trace the types: `new()` returns `InvoiceBuilder<Missing>`; `line` is defined for every `R` and returns `Self`, so the state is unchanged; `to` consumes the builder and returns `InvoiceBuilder<To>`; only `impl InvoiceBuilder<To>` has `build`. Each instantiation is a separate type after monomorphisation, and `Missing` is zero-sized, so the marker costs nothing: the builder measured 24 bytes without a recipient, exactly its `Vec`, and 48 with one. When a state carries no data at all (a connection that is `Open` or `Closed`), the field becomes `PhantomData<S>`, also zero-sized.

The API Guidelines' C-BUILDER describes builders without typestate: a constructor taking the required data, chainable optional settings, a terminal `build`. The standard library's builders (`std::process::Command`, `std::fs::OpenOptions`, `std::thread::Builder`) are run-time-checked, and report problems through the `io::Result` of `spawn` or `open`. Typestate builders are mostly generated: the `bon` crate's documentation says its builders use the typestate pattern, so a missing required member is a compile error.

When is it worth writing by hand? A concrete rule: **use typestate when the state changes only through method calls along one code path, never from data, the states are few (two to four) and ordered, and the misuse it prevents is expensive and unlikely to be caught by a test** (a request sent before it is signed, a transaction used after commit). If the state comes from data (a database row, a message, a user's choice at run time), it is an enum: an `Order<Shipped>` loaded from Postgres needs a `match` on the stored status to pick its type, which is the enum with extra steps. Typestate also has costs an enum does not: you cannot keep builders in different states in one `Vec`, every method that works in all states needs `impl<R>`, and error messages name type parameters a caller never wrote.

## What it costs, and where the community draws the line

| Technique | Buys | Costs | Stop when |
|---|---|---|---|
| Enum with data per variant | States that cannot be combined; exhaustive `match` | Moving data between variants on each transition; a mapping to and from the database row | A field really is independent of the state |
| Newtype | Arguments that cannot be swapped; a place for an invariant | Derives, `Display`, conversions; serde attributes | The value never leaves one function or DTO |
| Parsed type (private fields, `FromStr`/`TryFrom`) | Checks done once; infallible accessors | A module per type; `serde(try_from)`; an error type | The invariant spans several values or the database (uniqueness, foreign keys) |
| Enum instead of `bool` | Readable call sites; room for a third case | A type per flag | Never, for public APIs; for a private helper with one caller, a `bool` is fine |
| Typestate | Misuse is a compile error | Generics in every signature; no mixed collections; harder errors | The state comes from data, or there are more than a handful of states |

The written-down consensus is the API Guidelines (C-NEWTYPE, C-CUSTOM-TYPE, C-VALIDATE, C-STRUCT-PRIVATE, C-BUILDER) and the standard library's own types. The live argument is how far to go. One camp newtypes every identifier and quantity and parses every input; the other points at the boilerplate and the serde attributes, and keeps primitives inside a module where one person can see every use. This course's position: enums instead of flags and status strings always, because they cost almost nothing and remove whole classes of bugs; newtypes for identifiers and units that cross a module boundary; parsed types for any value with an invariant that more than one function relies on; typestate only by the rule above.

## When to break the rule

- **The type would encode an invariant it cannot hold.** "This email is not already registered" is true only at one instant in one database; it belongs in a unique index, not a type.
- **Wire and storage formats.** A row struct mirrors the table, with `Option` fields, and a JSON DTO mirrors the request. Keep them dumb, and parse them into domain types in one function at the edge; a parse failure there is a 400 or 422, mapped where [errors at the boundary](/learn/rust/errors-and-types/errors-at-the-boundary) maps every error.
- **Public API stability.** Adding a variant to a public enum is a breaking change for anyone who matched it exhaustively; `#[non_exhaustive]` buys freedom at the price of their wildcard.
- **Prototypes.** A `String` status is fine until the second function checks it.

## How it fails in production

**Symptom: the `users` table contains addresses without an `@`, although the code has an `Email` type with a validating constructor.** Diagnosis: `#[derive(Deserialize)]` on the newtype. The JSON request body built the struct directly and never called `parse` (the `LooseEmail` line above). Fix: `#[serde(try_from = "String")]` on every parsed type, and a test that deserialises an invalid value and expects an error.

**Symptom: after returns shipped, finance reports revenue above what the payment provider settled.** Diagnosis: a `_ => true` arm in `counts_as_revenue`, written before `Returned` existed, as traced above. Fix: list the variants in every function whose answer depends on the state; turn on `wildcard_enum_match_arm` for the domain crate with `#![warn(...)]`.

**Symptom: during a rolling deploy, consumers on the old version crash-loop on a queue of order events.** Diagnosis: the new version emits a variant the old enum does not have. With serde's internally tagged enums the old binary reports:

```text
Err(Error("unknown variant `returned`, expected one of `paid`, `shipped`, `cancelled`", line: 1, column: 20))
Ok(Unknown)
```

Fix: deploy readers before writers. Where a consumer may safely ignore what it does not understand, give its enum a unit variant marked `#[serde(other)]` (the second line), and count those events so the gap is visible.

## What a reviewer flags

- **A `status: String` or `kind: &str` field.** An enum, parsed where the value enters.
- **A `bool` next to an `Option` that implies it** (`is_paid` with `paid_at`). One source of truth: the variant.
- **`Option` fields that are present together in one state.** A variant carrying them.
- **`_ =>` or `matches!` deciding a per-state question.** List the variants.
- **Two parameters of the same primitive type** (`user_id: u64, order_id: u64`). Newtypes.
- **A `validate_x(&str) -> Result<(), E>` called in several places.** A parsed type whose constructor is the only check.
- **`#[derive(Deserialize)]` on a type with an invariant.** `#[serde(try_from = ...)]`.
- **`bool` and `Option<bool>` parameters at a public boundary.** Named alternatives.

## Exercises

```exercise
id: job-state-enum
title: "Fix it: a job that succeeds without ever starting"
prompt: |
  `Job` is a faithful port of a Python dataclass: three flags and four optional fields. It has two
  bugs. `succeed` works on a job that never started, and a job that failed, was retried and then
  succeeded still carries the old error. The tests describe the model a reviewer asked for: a
  `JobState` enum with the variants `Queued`, `Running { worker, started_at }`,
  `Succeeded { worker, finished_at }` and `Failed { worker, error }` (`worker` and `error` are
  `String`s, times are `u64`), returned by `Job::state(&self) -> &JobState`. The test file does
  not compile until it exists.

  Keep `TransitionError` and the method signatures. Done when the tests pass, clippy is quiet with
  `wildcard_enum_match_arm` and `match_wildcard_for_single_variants` added, and `Job` keeps no
  `bool` flags and no `Option` fields: the data each state needs lives in its variant.
languages: [rust]
starter:
  rust: |
    /// Why a transition was refused.
    #[derive(Debug, PartialEq, Eq)]
    pub struct TransitionError {
        pub action: &'static str,
        pub state: &'static str,
    }

    /// A background job, ported from a Python dataclass.
    #[derive(Debug)]
    pub struct Job {
        pub id: u64,
        pub running: bool,
        pub succeeded: bool,
        pub failed: bool,
        pub worker: Option<String>,
        pub started_at: Option<u64>,
        pub finished_at: Option<u64>,
        pub error: Option<String>,
    }

    impl Job {
        pub fn new(id: u64) -> Self {
            Job {
                id,
                running: false,
                succeeded: false,
                failed: false,
                worker: None,
                started_at: None,
                finished_at: None,
                error: None,
            }
        }

        pub fn id(&self) -> u64 {
            self.id
        }

        pub fn status(&self) -> &'static str {
            if self.running {
                "running"
            } else if self.succeeded {
                "succeeded"
            } else if self.failed {
                "failed"
            } else {
                "queued"
            }
        }

        fn refuse(&self, action: &'static str) -> TransitionError {
            TransitionError {
                action,
                state: self.status(),
            }
        }

        pub fn start(&mut self, worker: &str, at: u64) -> Result<(), TransitionError> {
            if self.running || self.succeeded {
                return Err(self.refuse("start"));
            }
            self.running = true;
            self.worker = Some(worker.to_string());
            self.started_at = Some(at);
            Ok(())
        }

        pub fn succeed(&mut self, at: u64) -> Result<(), TransitionError> {
            if self.succeeded {
                return Err(self.refuse("succeed"));
            }
            self.running = false;
            self.succeeded = true;
            self.finished_at = Some(at);
            Ok(())
        }

        pub fn fail(&mut self, error: &str) -> Result<(), TransitionError> {
            if !self.running {
                return Err(self.refuse("fail"));
            }
            self.running = false;
            self.failed = true;
            self.error = Some(error.to_string());
            Ok(())
        }

        pub fn retry(&mut self) -> Result<(), TransitionError> {
            if !self.failed {
                return Err(self.refuse("retry"));
            }
            self.failed = false;
            Ok(())
        }
    }
test_file:
  rust: |
    use exercise::*;

    fn running(worker: &str, at: u64) -> Job {
        let mut job = Job::new(1);
        job.start(worker, at).unwrap();
        job
    }

    #[test]
    fn a_new_job_is_queued() {
        let job = Job::new(1);
        assert_eq!(job.id(), 1);
        assert_eq!(job.state(), &JobState::Queued);
    }

    #[test]
    fn starting_records_the_worker_and_the_time() {
        let job = running("w1", 10);
        assert_eq!(
            job.state(),
            &JobState::Running {
                worker: "w1".to_string(),
                started_at: 10
            }
        );
    }

    #[test]
    fn a_success_keeps_the_worker_and_records_the_finish() {
        let mut job = running("w1", 10);
        job.succeed(25).unwrap();
        assert_eq!(
            job.state(),
            &JobState::Succeeded {
                worker: "w1".to_string(),
                finished_at: 25
            }
        );
    }

    #[test]
    fn a_job_that_never_started_cannot_succeed() {
        let mut job = Job::new(1);
        assert_eq!(
            job.succeed(25),
            Err(TransitionError {
                action: "succeed",
                state: "queued"
            })
        );
        assert_eq!(job.state(), &JobState::Queued);
    }

    #[test]
    fn a_failure_keeps_the_error_and_the_worker() {
        let mut job = running("w1", 10);
        job.fail("disk full").unwrap();
        assert_eq!(
            job.state(),
            &JobState::Failed {
                worker: "w1".to_string(),
                error: "disk full".to_string()
            }
        );
    }

    #[test]
    fn a_retried_job_starts_clean() {
        let mut job = running("w1", 10);
        job.fail("disk full").unwrap();
        job.retry().unwrap();
        assert_eq!(job.state(), &JobState::Queued);
        job.start("w2", 40).unwrap();
        job.succeed(55).unwrap();
        assert_eq!(
            job.state(),
            &JobState::Succeeded {
                worker: "w2".to_string(),
                finished_at: 55
            }
        );
    }

    #[test]
    fn a_finished_job_cannot_start_again() {
        let mut job = running("w1", 10);
        job.succeed(25).unwrap();
        assert_eq!(
            job.start("w2", 30),
            Err(TransitionError {
                action: "start",
                state: "succeeded"
            })
        );
    }

    #[test]
    fn only_a_failed_job_can_be_retried() {
        let mut job = running("w1", 10);
        assert_eq!(
            job.retry(),
            Err(TransitionError {
                action: "retry",
                state: "running"
            })
        );
    }
lints: [clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants]
forbid:
  - pattern: '\bbool\b'
    message: "Keep the state in one enum; no boolean flags beside it."
  - pattern: 'pub\s+struct\s+Job\s*\{[^}]*Option<'
    message: "A `Job`'s fields should not be optional: put the data each state needs in its variant."
hints:
  - "Each variant holds only what is true in that state: a `Succeeded` job has no error, so the retry bug cannot be written."
  - "`let JobState::Running { worker, .. } = &self.state else { return Err(self.refuse(\"succeed\")); };` checks the state and binds the worker in one statement."
  - "A `name(&self) -> &'static str` method on `JobState`, written as a full `match`, gives `TransitionError` its `state`."
time_limit_ms: 3000
```

```exercise
id: parse-the-signup
title: "Make it idiomatic: parse the email once"
prompt: |
  Every function in this sign-up module re-checks the email it is given, and two of them also
  normalise it, separately. The tests pass. The reviewer asks you to parse instead of validate:

  - define `Email` and `Username` inside a module of their own (privacy in Rust stops at the
    module), with private fields, and implement `FromStr` for each with `SignupError` as the error;
    the parser does the trimming and lowercasing;
  - store them in `User`, so `User` has no `String` fields;
  - delete the validators: no function that takes a `&str` and returns `bool`, and no function
    named `validate_…`, `check_…`, `is_valid_…` or `verify_…`;
  - keep what parsing learned, so `same_organisation` needs no fallback for an address without
    an `@`.

  Keep the public functions' signatures and `SignupError`. Done when the tests still pass, clippy
  is quiet, and none of the patterns above remains.
languages: [rust]
starter:
  rust: |
    #[derive(Debug, PartialEq, Eq)]
    pub enum SignupError {
        InvalidEmail(String),
        InvalidUsername(String),
    }

    /// What the sign-up form posts, unchecked.
    pub struct SignupForm<'a> {
        pub email: &'a str,
        pub username: &'a str,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct User {
        email: String,
        username: String,
    }

    impl User {
        pub fn email(&self) -> &str {
            &self.email
        }

        pub fn username(&self) -> &str {
            &self.username
        }
    }

    fn is_valid_email(raw: &str) -> bool {
        match raw.trim().split_once('@') {
            Some((local, domain)) => {
                !local.is_empty()
                    && !domain.contains('@')
                    && domain.contains('.')
                    && !domain.split('.').any(str::is_empty)
            }
            None => false,
        }
    }

    fn is_valid_username(raw: &str) -> bool {
        (3..=20).contains(&raw.len()) && raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    }

    pub fn sign_up(form: &SignupForm) -> Result<User, SignupError> {
        if !is_valid_email(form.email) {
            return Err(SignupError::InvalidEmail(form.email.to_string()));
        }
        if !is_valid_username(form.username) {
            return Err(SignupError::InvalidUsername(form.username.to_string()));
        }
        Ok(User {
            email: form.email.trim().to_lowercase(),
            username: form.username.to_string(),
        })
    }

    pub fn change_email(user: &mut User, raw: &str) -> Result<(), SignupError> {
        if !is_valid_email(raw) {
            return Err(SignupError::InvalidEmail(raw.to_string()));
        }
        user.email = raw.trim().to_lowercase();
        Ok(())
    }

    pub fn welcome_line(user: &User) -> String {
        // Checked at sign-up, but check again in case.
        if !is_valid_email(&user.email) || !is_valid_username(&user.username) {
            return "Welcome!".to_string();
        }
        format!(
            "Welcome, {}! We will write to {}.",
            user.username, user.email
        )
    }

    pub fn same_organisation(a: &User, b: &User) -> bool {
        if !is_valid_email(&a.email) || !is_valid_email(&b.email) {
            return false;
        }
        let domain = |email: &str| {
            email
                .split_once('@')
                .map(|(_, d)| d.to_string())
                .unwrap_or_default()
        };
        domain(&a.email) == domain(&b.email)
    }
test_file:
  rust: |
    use exercise::*;

    fn ada() -> User {
        let form = SignupForm {
            email: " Ada@Example.com ",
            username: "ada",
        };
        sign_up(&form).unwrap()
    }

    #[test]
    fn signing_up_normalises_the_email() {
        let user = ada();
        assert_eq!(user.email(), "ada@example.com");
        assert_eq!(user.username(), "ada");
    }

    #[test]
    fn an_email_without_an_at_sign_is_rejected() {
        let form = SignupForm {
            email: "ada.example.com",
            username: "ada",
        };
        assert_eq!(
            sign_up(&form),
            Err(SignupError::InvalidEmail("ada.example.com".to_string()))
        );
    }

    #[test]
    fn an_email_with_an_empty_domain_label_is_rejected() {
        let form = SignupForm {
            email: "ada@example..com",
            username: "ada",
        };
        assert_eq!(
            sign_up(&form),
            Err(SignupError::InvalidEmail("ada@example..com".to_string()))
        );
    }

    #[test]
    fn a_username_with_a_space_is_rejected() {
        let form = SignupForm {
            email: "ada@example.com",
            username: "ada lovelace",
        };
        assert_eq!(
            sign_up(&form),
            Err(SignupError::InvalidUsername("ada lovelace".to_string()))
        );
    }

    #[test]
    fn an_invalid_new_email_keeps_the_old_one() {
        let mut user = ada();
        assert_eq!(
            change_email(&mut user, "ada@"),
            Err(SignupError::InvalidEmail("ada@".to_string()))
        );
        assert_eq!(user.email(), "ada@example.com");
    }

    #[test]
    fn a_new_email_is_normalised_too() {
        let mut user = ada();
        change_email(&mut user, "ADA@Analytical.Engines").unwrap();
        assert_eq!(user.email(), "ada@analytical.engines");
    }

    #[test]
    fn the_welcome_line_names_the_user_and_the_address() {
        assert_eq!(
            welcome_line(&ada()),
            "Welcome, ada! We will write to ada@example.com."
        );
    }

    #[test]
    fn colleagues_share_an_email_domain() {
        let bob = sign_up(&SignupForm {
            email: "bob@example.com",
            username: "bob",
        })
        .unwrap();
        let eve = sign_up(&SignupForm {
            email: "eve@elsewhere.org",
            username: "eve",
        })
        .unwrap();
        assert!(same_organisation(&ada(), &bob));
        assert!(!same_organisation(&ada(), &eve));
    }
forbid:
  - pattern: 'fn\s+\w+\s*\([^)]*&\s*str[^)]*\)\s*->\s*bool'
    message: "A function that answers yes or no about a string is a validator; parse into `Email` or `Username` instead."
  - pattern: '\bfn\s+(?:validate|check|is_valid|verify)_\w*'
    message: "No separate validation function: the parser is the only check."
  - pattern: 'struct\s+User\s*\{[^}]*\bString\b'
    message: "A `User` holds parsed values (`Email`, `Username`), not `String`s."
  - pattern: '(?m)^pub\s+struct\s+(?:Email|Username)\b'
    message: "Define `Email` and `Username` inside their own module: at the crate root, every function could build one without parsing."
  - pattern: 'struct\s+(?:Email|Username)\s*\(\s*pub\b'
    message: "A public field lets any code build an unchecked value; keep it private."
  - pattern: 'struct\s+(?:Email|Username)\s*\{[^}]*\bpub\b'
    message: "A public field lets any code build an unchecked value; keep it private."
hints:
  - "`mod parsed { use super::SignupError; pub struct Email { address: String, at: usize } ... }` then `pub use parsed::{Email, Username};`."
  - "In `from_str`, trim and lowercase first, find the `@`, check the parts, and keep the `@`'s index: `domain()` then slices `&self.address[self.at + 1..]` and cannot fail."
  - "With `FromStr` in place, `sign_up` is `Ok(User { email: form.email.parse()?, username: form.username.parse()? })`."
time_limit_ms: 3000
```

## Senior signals

- You count a type's representable states and ask how many mean something; when most do not, you reach for an enum whose variants carry exactly their data.
- You treat a `_` or `matches!` arm on a domain enum as a decision about variants that do not exist yet, and list the variants wherever the answer depends on the state.
- You newtype identifiers and units that cross module boundaries, and you can say what it costs: derives, conversions, serde attributes.
- You parse at the edge into types with private fields and a fallible constructor, keep what parsing learned, and route serde through `try_from` so deserialisation cannot bypass it.
- You replace `bool` and `Option<bool>` parameters with named alternatives, citing C-CUSTOM-TYPE, and know clippy only catches the extremes.
- You use typestate for short, linear, data-independent protocols, and an enum when the state comes from data.
- You know where types stop: invariants that live in the database, wire formats, and public enums that need `#[non_exhaustive]`.

## Check yourself

```quiz
- q: |-
    A teammate adds `Enterprise` to `Plan` and changes nothing else. What happens?

    ```rust
    #[derive(Debug, Clone, Copy)]
    enum Plan {
        Free,
        Pro,
        Team,
    }

    fn seats(plan: Plan) -> u32 {
        match plan {
            Plan::Free => 1,
            _ => 10,
        }
    }

    fn main() {
        for plan in [Plan::Free, Plan::Pro, Plan::Team] {
            println!("{plan:?}: {}", seats(plan));
        }
    }
    ```
  options: ["It fails with E0004, since `Enterprise` is missing from the `match`", "It compiles, and `Enterprise` customers silently get 10 seats", "It compiles, then panics the first time `seats` gets `Enterprise`", "It compiles, but rustc warns that the `_` arm now covers a new variant"]
  answer: 1
  explanation: >-
    The wildcard arm already covers every variant other than Free, including ones added later, so the match stays exhaustive and the compiler has nothing to report. rustc gives no warning for it; clippy's wildcard_enum_match_arm (restriction) would. Listing Pro and Team explicitly would have turned the new variant into an E0004 at this match. Nothing panics: the wildcard is a real arm.
- q: |-
    `Email` values arrive inside JSON request bodies. What lets an address without an `@` become an `Email`?

    ```rust
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    pub struct Email(String);

    impl Email {
        pub fn parse(raw: &str) -> Option<Email> {
            raw.contains('@').then(|| Email(raw.to_lowercase()))
        }

        pub fn as_str(&self) -> &str {
            &self.0
        }
    }
    ```
  options: ["The derived `Deserialize`, which builds an `Email` without calling `parse`", "The tuple field, which is public because the struct itself is `pub`", "`raw.to_lowercase()`, which can remove the `@` from some addresses", "`then`, which builds the `Email` before `contains` has been checked"]
  answer: 0
  explanation: >-
    Derived Deserialize builds Email from any JSON string without calling parse, so a request body bypasses the check. #[serde(try_from = "String")] with a TryFrom impl routes deserialisation through the parser. The tuple field is private (it has no pub of its own), to_lowercase never removes characters, and bool::then runs its closure only when the condition is true.
- q: |-
    What does this print on x86-64?

    ```rust
    use std::mem::size_of;
    use std::num::NonZero;

    fn main() {
        println!(
            "{} {}",
            size_of::<Option<u32>>(),
            size_of::<Option<NonZero<u32>>>()
        );
    }
    ```
  options: ["`8 8`, since every `Option` needs a separate tag field", "`4 4`, since the compiler packs the tag into unused bits", "`8 4`, since zero is free to represent `None`", "`5 4`, since the tag of a plain `Option` takes one byte"]
  answer: 2
  explanation: >-
    Every bit pattern of a u32 is a valid value, so Option<u32> needs a separate tag, padded to the 4-byte alignment: 8 bytes. NonZero<u32> can never be zero, so Option uses the zero pattern for None and stays 4 bytes, which the NonZero documentation guarantees. Sizes are always multiples of the alignment, which rules out 5.
- q: |-
    Reviewing this function, what do you ask for?

    ```rust
    pub fn notify(user_id: u64, order_id: u64, urgent: bool, by_sms: bool) {
        println!("{user_id} {order_id} {urgent} {by_sms}");
    }

    fn main() {
        notify(42, 7, false, true);
    }
    ```
  options: ["Nothing: clippy's `fn_params_excessive_bools` would flag a real problem", "Swap the order of the two ids so that the order comes before the user", "Combine the two flags into one `u8` bit field to keep the signature short", "Newtypes for the two ids and named enums for urgency and channel"]
  answer: 3
  explanation: >-
    Two u64 ids and two bools are four arguments that can be swapped without a compile error, and the call site says nothing about what false and true mean. UserId and OrderId newtypes make a swap an E0308, and enums such as Urgency and Channel name each choice (C-NEWTYPE, C-CUSTOM-TYPE). fn_params_excessive_bools fires only above three bools, so its silence proves nothing; reordering or packing bits keeps the blindness.
- q: >-
    Orders are stored in Postgres with a status column. A teammate proposes Order<Pending>, Order<Paid> and Order<Shipped> typestate types so that ship() exists only on Order<Paid>. What is the strongest objection?
  options: ["Zero-sized type parameters add a word to each order in memory", "The state comes from data, so loading needs a match on the column anyway", "Rust cannot implement a method for only one instantiation of a type", "Typestate types cannot implement Serialize or Deserialize with serde"]
  answer: 1
  explanation: >-
    A row's status is known only at run time, so the repository has to match on it to decide which Order<S> to build, and callers that handle orders of any status need an enum wrapping the three types anyway: an enum with extra steps. Typestate pays off when the state changes only through method calls in one code path. Marker types are zero-sized, impl Order<Paid> is ordinary Rust, and serde works on generic types.
```
