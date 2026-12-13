---
slug: serde-in-depth
title: "serde in depth: the shape of your types is the schema"
description: Replace dictionary lookups with types serde can check, pick the attributes and enum representation that fit an API, tell absent from null in a PATCH, validate at the boundary, borrow instead of copy when it pays, and report which field failed, with the costs measured.
minutes: 50
difficulty: medium
tags: [rust, serde, json, api-design, validation, services, languages]
---
In Python, JSON is a dictionary until you decide otherwise:

```python
def parse_order(body: str) -> NewOrder:
    data = json.loads(body)
    return NewOrder(
        sku=data["sku"],
        quantity=int(data["quantity"]),
        gift_note=data.get("gift_note"),
    )
```

pydantic exists to stop exactly this, and many teams use it; the habit underneath, a bag of keys probed one at a time, is what a Python engineer ports first. In Rust it looks like this, because `serde_json::Value` is the nearest thing to a `dict`:

```rust
pub fn parse_order(body: &str) -> Result<NewOrder, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let sku = v["sku"].as_str().ok_or("sku is required")?.to_string();
    let quantity = v["quantity"].as_u64().ok_or("quantity is required")? as u32;
    let gift_note = v.get("gift_note").and_then(|n| n.as_str()).map(String::from);
    Ok(NewOrder {
        sku,
        quantity,
        gift_note,
    })
}
```

```text
{"sku": "AB-123", "quantity": 2, "gift_note": "Happy birthday"}
  -> Ok(NewOrder { sku: "AB-123", quantity: 2, gift_note: Some("Happy birthday") })
{"sku": "AB-123", "quantity": 4294967297}
  -> Ok(NewOrder { sku: "AB-123", quantity: 1, gift_note: None })
{"sku": "AB-123", "quantity": 2, "giftNote": "Happy birthday"}
  -> Ok(NewOrder { sku: "AB-123", quantity: 2, gift_note: None })
{"sku": "AB-123", "quantity": 2, "gift_note": 42}
  -> Ok(NewOrder { sku: "AB-123", quantity: 2, gift_note: None })
{"sku": "AB-123", "quantity": "2"}
  -> Err("quantity is required")
```

Four of five inputs are wrong, and only one fails. The review:

1. **`as u32` truncates.** 4,294,967,297 is 2^32 + 1, so the order is for one mug. `as` between integer types never fails; it wraps.
2. **An unknown key is silently ignored.** The client wrote `giftNote`, the note vanished, and the customer's gift arrived without it. Nobody will ever see an error.
3. **A wrong type becomes "absent".** `"gift_note": 42` is a client bug; `and_then(as_str)` turned it into `None`.
4. **The message lies.** `"quantity": "2"` reports that quantity is missing. The code checked the type and the presence in one step and reported the wrong one.

The same struct, with the parsing derived:

```rust
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOrder {
    pub sku: String,
    pub quantity: u32,
    pub gift_note: Option<String>,
}

pub fn parse_order(body: &str) -> Result<NewOrder, serde_json::Error> {
    serde_json::from_str(body)
}
```

```text
{"sku": "AB-123", "quantity": 2, "gift_note": "Happy birthday"}
  -> Ok(NewOrder { sku: "AB-123", quantity: 2, gift_note: Some("Happy birthday") })
{"sku": "AB-123", "quantity": 4294967297}
  -> Err(invalid value: integer `4294967297`, expected u32 at line 1 column 40)
{"sku": "AB-123", "quantity": 2, "giftNote": "Happy birthday"}
  -> Err(unknown field `giftNote`, expected one of `sku`, `quantity`, `gift_note` at line 1 column 43)
{"sku": "AB-123", "quantity": 2, "gift_note": 42}
  -> Err(invalid type: integer `42`, expected a string at line 1 column 48)
{"sku": "AB-123", "quantity": "2"}
  -> Err(invalid type: string "2", expected u32 at line 1 column 33)
```

Every bad input is rejected with a message that says what was expected and where. The struct is the schema: its field names are the keys, its field types are the checks, and `Option` is the only way a field may be missing.

## The model: data structures, data formats, and 29 types between them

serde's own documentation ("The Serde data model", on serde.rs) describes it in one move. Every Rust data structure is mapped onto a small data model of 29 types: fourteen primitives, strings and bytes, `option`, unit, newtypes, sequences, tuples, maps and structs, and the four kinds of enum variant. A data structure's `Serialize` and `Deserialize` implementations map it into and out of that model; a data format's `Serializer` and `Deserializer` map the model into and out of bytes. JSON, TOML, YAML, MessagePack and postcard are each one `Serializer`/`Deserializer` pair, and your `NewOrder` works with all of them without knowing they exist.

Two consequences matter in practice. First, `#[derive(Deserialize)]` generates code at compile time: the crate documentation's design note is that serde avoids the runtime reflection other languages rely on, so there is no schema object consulted per request, only a `match` on field names compiled into your binary. Second, deserialisation is driven by the type, not the input: the generated code asks the format for "a struct with these fields", and the format reports what it found. That is why serde's errors say "expected u32", and why a field you did not declare can be detected at all.

## The attributes you will use, and the bug each prevents

```rust
fn default_page_size() -> u32 {
    50
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListOrders {
    #[serde(default = "default_page_size")]
    pub page_size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(alias = "customer")]
    pub customer_id: u64,
}
```

```text
{"customerId": 7} -> ListOrders { page_size: 50, cursor: None, customer_id: 7 }
  serialised: {"pageSize":50,"customerId":7}
{"customer": 7, "pageSize": 10, "cursor": "b3JkZXI6OTk="} -> ListOrders { page_size: 10, cursor: Some("b3JkZXI6OTk="), customer_id: 7 }
  serialised: {"pageSize":10,"cursor":"b3JkZXI6OTk=","customerId":7}
{"customer_id": 7} -> Err(unknown field `customer_id`, expected one of `pageSize`, `cursor`, `customer`, `customerId` at line 1 column 14)
```

| Attribute | What it does | The bug it prevents |
|---|---|---|
| `rename_all = "camelCase"` (container), `rename = "..."` (field) | Maps Rust's `snake_case` to the wire's convention | Hand-renamed keys drifting between request and response types; a field renamed in Rust and silently in the API |
| `default`, `default = "path"` | Fills a missing field from `Default` or a function | `Option` used for "has a default", and `unwrap_or(50)` repeated in every handler |
| `skip_serializing_if = "Option::is_none"` | Leaves the key out instead of writing `null` | Clients that treat `"cursor": null` as "a cursor with no value" |
| `skip` | Never reads or writes the field | An internal field (a password hash) leaking into a response |
| `alias = "..."` | Accepts an old name on input | Breaking old clients when you rename a field (aliases are exact: `rename_all` does not apply to them, as the third line shows) |
| `deny_unknown_fields` | Errors on any key it does not know | Typos and stale clients silently doing nothing |
| `flatten` | Inlines another struct's fields, or collects the rest into a map | Copy-pasted pagination fields in thirty request types |
| `with`, `serialize_with`, `deserialize_with` | Use your functions for one field | A wrapper type per wire quirk; the next sections use them twice |
| `transparent` | A one-field struct serialises as its field | `{"0": 42}` where a newtype id should be `42` |
| `try_from = "T"`, `into = "T"`, `from` | Deserialise through `TryFrom<T>`, serialise through `Into<T>` | A validated type that serde can build without validation |

`flatten` and `deny_unknown_fields` deserve a warning, because they meet in every codebase that has both. serde.rs's container attribute page is explicit: `deny_unknown_fields` "is not supported in combination with flatten, neither on the outer struct nor on the flattened field." What "not supported" means depends on the case:

```rust
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub query: String,
    #[serde(flatten)]
    pub paging: Paging,
}

/// Keeps whatever else the client sent, for forwarding.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tagged {
    pub query: String,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}
```

```text
{"query": "mug", "page_size": 10} -> Ok(Search { query: "mug", paging: Paging { page_size: 10 } })
{"query": "mug", "page_size": 10, "pageSize": 99} -> Err("unknown field `pageSize` at line 1 column 49")
{"query": "mug", "utm_source": "mail"} -> Err("unknown field `utm_source` at line 1 column 38")
```

With serde 1.0.230 the flattened struct happens to work (the error has lost its list of expected fields), and the flattened catch-all map never receives anything, because the outer struct rejects every key first. Do not depend on the first case surviving an upgrade: when you need both, validate unknown keys yourself or drop `flatten`.

## Absent, null and present: the PATCH problem

JSON has three states for a field (missing, `null`, a value); `Option<T>` has two. For a POST that is fine: missing and `null` both mean "not given". For a PATCH it is a bug, because "leave it alone" and "clear it" are different requests. The obvious type, `Option<Option<T>>`, does not help on its own: serde's `Option` deserialiser reads `null` as `None` at the outer level.

```rust
#[derive(Debug, Deserialize)]
pub struct NaivePatch {
    pub reminder_hour: Option<Option<u8>>,
}

#[derive(Debug, Deserialize)]
pub struct ProfilePatch {
    #[serde(default, deserialize_with = "present")]
    pub reminder_hour: Option<Option<u8>>,
}

/// A field that is in the body, even as `null`, becomes `Some(..)`;
/// `#[serde(default)]` makes a missing one `None`.
fn present<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}
```

```text
{}                         naive: None         fixed: None
{"reminder_hour": null}    naive: None         fixed: Some(None)
{"reminder_hour": 7}       naive: Some(Some(7)) fixed: Some(Some(7))
```

Trace the fixed version. For `{}`, the field never appears, so `deserialize_with` is never called and `default` supplies `None`. For `null`, the field appears, `present` runs, `Option::<u8>::deserialize` reads `null` as `None`, and `.map(Some)` wraps it: `Some(None)`, "clear it". For `7`, the same path gives `Some(Some(7))`. This app's `PATCH /api/auth/me` body does exactly this for one field, in `crates/core/src/auth/service.rs`:

```rust repo:crates/core/src/auth/service.rs
    /// Local hour (0 to 23) for the reminder email; `null` turns it off.
    /// Absent leaves it as it is.
    #[serde(default, deserialize_with = "present")]
    pub reminder_hour: Option<Option<i16>>,
    pub onboarded: Option<bool>,
}

/// Tells a field sent as `null` (`Some(None)`) from one left out (`None`).
fn present<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}
```

The same struct shows the alternative: `target_company: Option<String>` cannot be cleared with `null`, so the service treats an empty string as "clear" (`Set(Some(v).filter(|s| !s.trim().is_empty()))`). That works, and it is a second convention a client must learn. `Option<Option<T>>` reads poorly at use sites (`Some(None)` means "clear"), so a codebase with many PATCH endpoints usually defines a three-variant enum once, `enum Patch<T> { Missing, Null, Value(T) }` with `#[serde(default)]` and a small `Deserialize` impl, and `serde_with` ships the double-option helper as `serde_with::rust::double_option`.

## Enum representations

How an enum looks on the wire is a choice with four answers, and the default is rarely the one an HTTP API wants:

```rust
#[derive(Debug, Serialize, Deserialize)]
pub enum External {
    Shipped { tracking: String },
    Refunded { amount_cents: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Internal {
    Shipped { tracking: String },
    Refunded { amount_cents: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum Adjacent {
    Shipped { tracking: String },
    Refunded { amount_cents: u64 },
}
```

(and `#[serde(untagged)] enum Untagged`, the same two variants). What each writes, and what each says when a client sends a refund whose amount is a string, or a variant this version does not know:

```text
Serialised:
  external  {"Shipped":{"tracking":"1Z999"}}
  internal  {"type":"Shipped","tracking":"1Z999"}
  adjacent  {"type":"Shipped","data":{"tracking":"1Z999"}}
  untagged  {"tracking":"1Z999"}
A refund whose amount is a string:
  external  {"Refunded": {"amount_cents": "1500"}}
            -> error: invalid type: string "1500", expected u64 at line 1 column 36
  internal  {"type": "Refunded", "amount_cents": "1500"}
            -> error: invalid type: string "1500", expected u64
  adjacent  {"type": "Refunded", "data": {"amount_cents": "1500"}}
            -> error: invalid type: string "1500", expected u64 at line 1 column 52
  untagged  {"amount_cents": "1500"}
            -> error: data did not match any variant of untagged enum Untagged
A variant this version does not know:
  internal  {"type": "Lost", "at": "depot"}
            -> error: unknown variant `Lost`, expected `Shipped` or `Refunded` at line 1 column 15
  untagged  {"at": "depot"}
            -> error: data did not match any variant of untagged enum Untagged
Untagged picks the first variant that fits:
  untagged  {"tracking": "1Z999", "amount_cents": 1500}
            -> Shipped { tracking: "1Z999" }
```

The internally tagged error has lost its line and column. To find the tag it must read the whole object first, so serde buffers it into an intermediate value and deserialises the variant from that; positions are gone by then. Untagged tries each variant in order against the buffered value and reports none of their errors, which serde.rs's container attribute page states plainly: when no variant matches, `untagged` "does not produce an informative error". It also accepts input meant for another variant if an earlier one fits, as the last line shows. Measured on 30,000 events of three variants, best of nine (serde 1.0.230, serde_json 1.0.157, `rustc 1.98.1 -O`, a 32-thread Ryzen 9 9950X3D under WSL2; three runs agreed within 8%):

| Representation | Bytes per event | Time per event | Errors on bad input | Right for |
|---|---|---|---|---|
| Externally tagged (default) | 66 | 74–75 ns | Precise, with position | Rust-to-Rust formats, config files; reads oddly in a JSON API |
| Internally tagged, `tag = "type"` | 71 | 130–131 ns | Precise, no position | JSON APIs and events: the shape most clients expect (struct and unit variants only) |
| Adjacently tagged | 80 | 105–113 ns | Precise, with position | When variant payloads are not objects (strings, arrays) |
| Untagged | 53 | 174–179 ns | "did not match any variant" | Accepting two shapes of one thing (a number or a string), never a union of message types |

The cost differences are tens of nanoseconds per event, which matters for a pipeline consuming millions of events a second and not for a request handler. The error quality matters everywhere. The rule this course uses: internally tagged for JSON APIs, with `rename_all` on the enum so variants follow the API's casing; untagged only inside a field, for "this value may be written two ways". The [make illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable) lesson shows `#[serde(other)]` for a catch-all variant when a reader must tolerate tags it does not know yet.

## Validating at the boundary

A type can carry more than a shape. `#[serde(try_from = "String")]` makes serde deserialise a `String` and then call your `TryFrom<String>`, so an invalid value is rejected during deserialisation and a `Sku` that exists is a valid one:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Sku(String);

impl TryFrom<String> for Sku {
    type Error = String;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        let b = s.as_bytes();
        let ok = b.len() == 6
            && b[..2].iter().all(u8::is_ascii_uppercase)
            && b[2] == b'-'
            && b[3..].iter().all(u8::is_ascii_digit);
        if ok {
            Ok(Sku(s))
        } else {
            Err(format!(
                "invalid sku `{s}`: expected two capital letters, a dash and three digits"
            ))
        }
    }
}
```

```text
{"sku": "AB-123", "quantity": 2}
  -> NewLine { sku: Sku("AB-123"), quantity: 2 }
{"sku": "ab-12", "quantity": 2}
  -> error: invalid sku `ab-12`: expected two capital letters, a dash and three digits at line 1 column 15
{"sku": "AB-123", "quantity": 0}
  -> error: invalid value: integer `0`, expected a nonzero u32 at line 1 column 31
```

The standard library already has some of these types: `quantity: NonZeroU32` rejects zero with no code at all. The other approach is a separate validation pass with attribute rules, the `validator` crate (`#[validate(length(min = 1, max = 80))]`, then `input.validate()?`) or `garde`, which does the same with a different rule syntax. The two answer different questions. A parsed type is about *values that may not exist anywhere in the program*; a validation pass is about *what this endpoint accepts*, including rules that relate fields, rules that need the database, and error lists a form can display field by field.

This app draws the line here. Request bodies are typed structs, closed sets are enums (`LessonStatus` with `rename_all = "snake_case"`, so `"done"` is rejected by serde), and lengths and ranges are `validator` rules checked by the service:

```rust repo:crates/core/src/auth/service.rs
#[derive(Debug, Deserialize, Validate)]
pub struct RegisterInput {
    #[validate(email(message = "must be a valid email address"))]
    #[validate(length(max = 320))]
    pub email: String,
```

`From<validator::ValidationErrors> for AppError` turns the errors into "field: message" lines and a 422. What it does not do is put `deny_unknown_fields` on any request body, though every struct that parses lesson front matter has it: authored content must fail the build on a typo, while an old browser tab talking to a newly deployed server should not fail on a field the server stopped reading. That is a deliberate trade, and the community argument about it is below. And `NewComment.target_kind` is a `String` checked by `validate_target` in the service; a reviewer would ask for an enum.

## Numbers and time

JSON has one number type, and JavaScript reads it as an IEEE double, exact for integers only up to 2^53 (9,007,199,254,740,992). serde_json writes a `u64` exactly; the browser rounds it:

```rust
/// Serialises a `u64` as a JSON string, and accepts it back as one.
mod id_string {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(id: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(id)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Order {
    #[serde(with = "id_string")]
    pub id: u64,
    pub legacy_id: u64,
    pub total_cents: u64,
    pub placed_at: DateTime<Utc>,
}
```

```text
{"id":"9007199254740993","legacy_id":9007199254740993,"total_cents":1999,"placed_at":"2026-12-13T09:30:00Z"}
round trip: id 9007199254740993 placed_at 2026-12-13 09:30:00 UTC
0.1 + 0.2 as f64 = 0.30000000000000004
```

The same JSON, read by Node 24:

```text
id: 9007199254740993  legacy_id: 9007199254740992  legacy_id === 9007199254740992: true
```

No error anywhere: the client now holds a different order's id. Snowflake-style 64-bit ids and database `BIGINT`s cross 2^53 sooner than people expect, so ids that leave the server as JSON go as strings (`with = "id_string"` above, or `serde_with`'s `DisplayFromStr`). Money never goes through `f64` (the last line); send integer minor units (`total_cents`) or a decimal string (the `rust_decimal` crate has serde support for both). Time types serialise through their own serde features: chrono's `serde` feature writes `DateTime<Utc>` as RFC 3339, as above, and the `time` crate's serde support offers the same through its `time::serde::rfc3339` module. Prefer an instant with an offset on the wire; a naive local time is a bug report waiting for a time-zone change.

## Borrowed deserialisation

`String` fields copy every string out of the input. A struct that borrows from the input instead, with `&'a str` fields, copies nothing, and the `'de` lifetime on `Deserialize<'de>` is how serde expresses it (serde.rs, "Deserializer lifetimes"). It works only when the bytes in the input are the string's bytes, which is not the case when the JSON string contains an escape:

```rust
#[derive(Debug, Deserialize)]
pub struct LineRef<'a> {
    pub sku: &'a str,
    pub name: &'a str,
}

#[derive(Debug, Deserialize)]
pub struct LineCow<'a> {
    #[serde(borrow)]
    pub sku: Cow<'a, str>,
    #[serde(borrow)]
    pub name: Cow<'a, str>,
}
```

```text
&str: LineRef { sku: "AB-123", name: "Blue mug" }
Cow:  sku borrowed, name borrowed (Blue mug)
&str: error: invalid type: string "Blue \"Classic\" mug", expected a borrowed string at line 1 column 48
Cow:  sku borrowed, name owned (Blue "Classic" mug)
```

`&str` and `&[u8]` fields borrow automatically; anything else, `Cow` included, borrows only with `#[serde(borrow)]`, and without it a `Cow` is always owned. `&str` is a trap for any input a user can write: it works in every test with plain ASCII and fails on the first customer whose product name contains a quote. `Cow<'a, str>` with `borrow` is the safe zero-copy type: borrowed when it can be, owned when it must be. It also needs an input that lives long enough: a reader (`from_reader`) cannot lend anything, so serde.rs says to use `DeserializeOwned` (a type that borrows nothing) when the input is dropped before the result is used. That is axum's case, and its `Json<T>` requires `T: DeserializeOwned` because the body buffer is freed when the extractor returns:

```rust fails
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

#[derive(Deserialize)]
struct LineRef<'a> {
    sku: &'a str,
}

async fn add_line(Json(line): Json<LineRef<'_>>) -> String {
    line.sku.to_string()
}

pub fn app() -> Router {
    Router::new().route("/lines", post(add_line))
}
```

```text
error: implementation of `Deserialize` is not general enough
  --> examples/jsonborrow.rs:15:35
   |
15 |     Router::new().route("/lines", post(add_line))
   |                                   ^^^^^^^^^^^^^^ implementation of `Deserialize` is not general enough
   |
   = note: `LineRef<'_>` must implement `Deserialize<'de>`
   = note: ...but `LineRef<'_>` actually implements `Deserialize<'0>`, for some specific lifetime `'0`
```

To borrow in a handler, take the body as `Bytes` (the last extractor) and call `serde_json::from_slice` yourself, so the bytes outlive the borrowed struct. Is it worth it? One order with 200 lines (17 KB), parsed 1,000 times, best of nine, with a counting global allocator (same versions and machine; three runs agreed within 2%):

| Target type | No escapes | One name in ten escaped |
|---|---|---|
| `String` fields | 21.4 µs, 409 allocations | 22.3 µs, 412 allocations |
| `&str` fields | 14.0 µs, 7 allocations | fails at the first escaped name |
| `Cow<str>` with `borrow` | 15.5 µs, 7 allocations | 16.4 µs, 30 allocations |
| `serde_json::Value` | 52.2 µs, 1,413 allocations | 52.7 µs, 1,416 allocations |

Borrowing saves about a third of the parse time and 98% of the allocations, which is real for a log shipper or a proxy parsing every message, and a few microseconds against a millisecond database call in a CRUD handler. Owned types are the default for services: they cross `.await` and `tokio::spawn` without lifetime trouble. Borrow in hot, synchronous parsing paths, and use `Cow`.

## `Value` and `RawValue`

`serde_json::Value` cost 2.4 times the typed parse and 3.5 times the allocations above, and that is the smaller problem: every field access afterwards is a lookup and a type check that can fail at run time, as the opening showed. Reaching for `Value` is the Python habit. It is right when the JSON really is open-ended: a user-defined metadata blob stored as JSONB, a schema you do not own and only partly read, or a test asserting on a response (`json!` against `Value` is how this course's tests compare bodies). For JSON you only pass along, `RawValue` keeps it as the exact text without parsing it into a tree:

```rust
/// A webhook envelope: the service reads `kind` and `id`, and stores the
/// payload exactly as the sender wrote it (for signatures and replays).
#[derive(Deserialize, Serialize)]
pub struct Envelope<'a> {
    pub kind: &'a str,
    pub id: &'a str,
    #[serde(borrow)]
    pub payload: &'a RawValue,
}
```

```text
refund evt_91 -> stored payload: {"amount": 1500,  "note": "late"}
```

The double space survives: the bytes are the sender's (it needs serde_json's `raw_value` feature).

## When a derive is not enough

Attributes cover most wire quirks. When a value can arrive in two shapes, a hand-written `Deserialize` takes about forty lines, and the shape of it is worth knowing once: you implement a `Visitor`, whose `visit_*` methods say what to build from each kind of input the format reports, and whose `expecting` completes serde's error sentence.

```rust
impl<'de> Visitor<'de> for TimeoutVisitor {
    type Value = Timeout;

    // Completes the sentence "invalid type: ..., expected ...".
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a number of seconds or a string such as \"30s\" or \"5m\"")
    }

    fn visit_u64<E: de::Error>(self, secs: u64) -> Result<Timeout, E> {
        Ok(Timeout(Duration::from_secs(secs)))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Timeout, E> {
        let (digits, unit) = text.split_at(text.len().saturating_sub(1));
        let n: u64 = digits
            .parse()
            .map_err(|_| E::invalid_value(de::Unexpected::Str(text), &self))?;
        match unit {
            "s" => Ok(Timeout(Duration::from_secs(n))),
            "m" => Ok(Timeout(Duration::from_secs(n * 60))),
            _ => Err(E::invalid_value(de::Unexpected::Str(text), &self)),
        }
    }
}

impl<'de> Deserialize<'de> for Timeout {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Timeout, D::Error> {
        d.deserialize_any(TimeoutVisitor)
    }
}
```

```text
30     -> 30s
"30s"  -> 30s
"5m"   -> 300s
"5h"   -> error: invalid value: string "5h", expected a number of seconds or a string such as "30s" or "5m" at line 1 column 46
true   -> error: invalid type: boolean `true`, expected a number of seconds or a string such as "30s" or "5m" at line 1 column 46
```

`deserialize_any` asks the format what the next value is, which only self-describing formats (JSON, YAML, TOML) can answer; for a binary format such as bincode you would call `deserialize_str` and accept one shape. Before writing a visitor, check `serde_with`: its `#[serde_as]` attribute and adapters (`DisplayFromStr`, `DurationSeconds`, `OneOrMany`, `NoneAsEmptyString`, the double option above) cover most cases a team would otherwise hand-write.

## Which field failed

serde_json's errors give a line and column, which a client cannot map to a field of a nested body. `serde_path_to_error` wraps any deserializer and records the path. This repository uses it without naming it: it is a dependency of axum, whose `Json` (and, since 0.8.0, `Query` and `Form`) extractors run through it. Using it directly is two lines:

```rust
    let de = &mut serde_json::Deserializer::from_str(body);
    let located = serde_path_to_error::deserialize::<_, NewOrder>(de).unwrap_err();
    println!(
        "serde_path_to_error: {} -> {}",
        located.path(),
        located.inner()
    );
```

The same nested body (its third line has `"quantity": -1`) through serde_json, through `serde_path_to_error`, and through an axum `Json<NewOrder>` handler:

```text
serde_json:          invalid value: integer `-1`, expected u32 at line 4 column 38
serde_path_to_error: lines[2].quantity -> invalid value: integer `-1`, expected u32 at line 4 column 38
axum Json:           422 Unprocessable Entity Failed to deserialize the JSON body into the target type: lines[2].quantity: invalid value: integer `-1`, expected u32 at line 4 column 38
```

Outside axum, use it wherever a person will read the error: configuration files, imported documents, queue messages that fail validation. The path is what turns "invalid value at line 4" into "the third line's quantity".

## Other formats, and your shape as public API

The same derives serve every format. TOML and YAML are for configuration a person edits (this repository parses lesson front matter with `serde_yaml_ng`); MessagePack, CBOR, postcard and bincode are compact binary formats for internal RPC, caches and queues, where both ends are Rust or the schema is fixed. Two cautions carry over: binary formats are usually not self-describing, so untagged enums and `deserialize_any` do not work, and adding a field to a struct can change a positional encoding in a way it never would in JSON. Protocol Buffers (via `prost`) is a separate ecosystem, schema-first rather than derive-first.

Whatever the format, the derived shape of a public type *is* its wire contract. Renaming a field, changing `rename_all`, switching an enum's representation, removing `skip_serializing_if` (which turns absent into `null`) or tightening a type are breaking changes for every client, exactly like removing a public function; the [modules, visibility and semver](/learn/rust/traits-and-api-design/modules-visibility-and-semver) lesson covers the library side. Rename with `#[serde(rename = "old_name")]` on the new field, or accept both with `alias` while clients migrate. A snapshot test of each public type's JSON (the [testing Rust services](/learn/rust/services-in-rust/testing-rust-services) lesson shows one) turns an accidental contract change into a failing diff.

## What the community settled on, and where it still argues

Settled: derive, do not hand-parse; typed request and response structs per endpoint, separate from database models; `rename_all` once per type; internally tagged enums in JSON APIs; parsed newtypes through `try_from`; `Option` only for fields that may really be missing; ids that cross into JavaScript as strings; money as integers or decimal strings.

Still argued:

- **`deny_unknown_fields` on request bodies.** For: typos and stale clients fail loudly. Against: the robustness principle, and rolling deploys, where a new client may reach an old server; this app chose leniency for bodies. This course's position: deny on configuration, authored content and PATCH bodies always (a misspelt field in a PATCH is a silent no-op), and on other request bodies when the server deploys before its clients. Never deny when deserialising another service's *responses*: tolerate fields you do not read.
- **One type per endpoint or shared types.** Sharing a `User` between the database row, the request and the response saves code until a field must differ; then it leaks a password hash. Separate types, with `From` conversions.
- **`validator` or parsed types.** Both, at different layers: types for values, rules for endpoint policy.

## When to break the rule

- **A body you only forward**: `RawValue` or `Bytes`; typing it is wasted work and a source of rejections.
- **Exploratory or one-off scripts**: `Value` is fine; a migration script that reads a third-party export once does not need a schema.
- **A hot path parsing large messages**: borrowed `Cow` types, or a format-specific crate (`simd-json`) after measuring.
- **Talking to a client you cannot change** that sends `"true"` for a boolean or numbers as strings: `deserialize_with` or `serde_with` on those fields, documented as quirks, not a reason to type the whole body as `Value`.

## How it fails in production

**Symptom: some customers' orders show another customer's details in the web app; the server logs are correct.** Diagnosis: ids above 2^53 serialised as JSON numbers and rounded by `JSON.parse`; two ids that differ only in the last digits collide in the browser. Fix: serialise ids as strings, with a test that round-trips an id above 2^53, and keep accepting numbers on input for a deploy cycle if old clients send them.

**Symptom: users report that clearing a field in their profile "does not stick"; the request is a 200.** Diagnosis: the PATCH type is `Option<T>`, so `"field": null` deserialises as "absent". Fix: `Option<Option<T>>` with `default` and a `present`-style `deserialize_with`, or a `Patch<T>` enum, and a test per nullable field for all three states. The first exercise is this bug.

**Symptom: after a partner adds an event type, the consumer's error rate jumps and its logs say "data did not match any variant of untagged enum Event".** Diagnosis: an untagged enum for a union of message types: an unknown shape fails every variant, and the error names none. Fix: an internally tagged enum with a `#[serde(other)] Unknown` variant that is counted and skipped, so new event types are visible rather than fatal.

**Symptom: an endpoint's p99 latency and memory climb with payload size, and the profile is full of `BTreeMap` and `String` allocation.** Diagnosis: the handler deserialises into `Value` and then walks it. Fix: typed structs (2.4 times faster and 3.5 times fewer allocations on the measured payload), `RawValue` for the parts it forwards.

## What a reviewer flags

- **`serde_json::Value` and string keys in a handler.** Type the body.
- **`as` casts on numbers from input.** Let serde reject out-of-range values, or use `try_from`.
- **`#[derive(Deserialize)]` on a type with an invariant.** `#[serde(try_from = "...")]`.
- **`Option<T>` in a PATCH body for a field that can be cleared.** Three states need three values.
- **`#[serde(untagged)]` on an enum of message types.** Internally tagged.
- **`u64` ids or `f64` money in a JSON response.** Strings and integer minor units.
- **`&'a str` fields for user-written text.** `Cow<'a, str>` with `#[serde(borrow)]`, or owned.
- **A field renamed in a response type with no `rename` or alias.** It is an API change; treat it as one.
- **`deny_unknown_fields` next to `flatten`.** Not supported; one of them goes.

## Exercises

```exercise
id: absent-null-or-value
title: "Fix it: a PATCH that cannot tell absent from null"
prompt: |
  `PATCH /profile` should follow the usual contract: a field left out of the body stays as it is,
  a value replaces it, and `null` clears it. `bio` and `reminder_hour` can be cleared;
  `display_name` cannot, so `"display_name": null` is a 422. A field the profile does not have,
  such as a misspelt `reminderHour`, is also a 422 rather than a silent no-op.

  Today `null` is read as "left out", so nothing can be cleared, and unknown fields are ignored.
  Change `ProfilePatch` and `patch_profile` so the tests pass. `Profile`, `app` and the 0 to 23
  check stay as they are. Done when the tests pass and clippy is quiet.
languages: [rust]
starter:
  rust: |
    use std::sync::{Arc, Mutex};

    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::get;
    use axum::{Json, Router};
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, PartialEq, Serialize)]
    pub struct Profile {
        pub display_name: String,
        pub bio: Option<String>,
        /// Local hour (0 to 23) for the daily reminder; `None` means no reminder.
        pub reminder_hour: Option<u8>,
    }

    /// `PATCH /profile`: a field left out stays as it is; a field sent as `null`
    /// is cleared (only `bio` and `reminder_hour` can be); a value replaces it.
    #[derive(Debug, Deserialize)]
    pub struct ProfilePatch {
        pub display_name: Option<String>,
        pub bio: Option<String>,
        pub reminder_hour: Option<u8>,
    }

    type Shared = Arc<Mutex<Profile>>;

    async fn get_profile(State(profile): State<Shared>) -> Json<Profile> {
        Json(profile.lock().unwrap().clone())
    }

    async fn patch_profile(
        State(profile): State<Shared>,
        Json(patch): Json<ProfilePatch>,
    ) -> Result<Json<Profile>, (StatusCode, String)> {
        let mut profile = profile.lock().unwrap();
        if let Some(hour) = patch.reminder_hour
            && hour > 23
        {
            let msg = format!("reminder_hour must be 0 to 23, got {hour}");
            return Err((StatusCode::UNPROCESSABLE_ENTITY, msg));
        }
        if let Some(name) = patch.display_name {
            profile.display_name = name;
        }
        if let Some(bio) = patch.bio {
            profile.bio = Some(bio);
        }
        if let Some(hour) = patch.reminder_hour {
            profile.reminder_hour = Some(hour);
        }
        Ok(Json(profile.clone()))
    }

    pub fn app(initial: Profile) -> Router {
        Router::new()
            .route("/profile", get(get_profile).patch(patch_profile))
            .with_state(Arc::new(Mutex::new(initial)))
    }
test_file:
  rust: |
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use exercise::*;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    fn alice() -> Profile {
        Profile {
            display_name: "Alice".into(),
            bio: Some("Backend engineer".into()),
            reminder_hour: Some(8),
        }
    }

    async fn send(app: &Router, method: &str, body: Option<&str>) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri("/profile");
        if body.is_some() {
            req = req.header("content-type", "application/json");
        }
        let body = Body::from(body.unwrap_or("").to_owned());
        let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn patch(body: &str) -> (StatusCode, Value, Value) {
        let app = app(alice());
        let (status, reply) = send(&app, "PATCH", Some(body)).await;
        let (_, stored) = send(&app, "GET", None).await;
        (status, reply, stored)
    }

    #[tokio::test]
    async fn an_empty_patch_changes_nothing() {
        let (status, _, stored) = patch("{}").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            stored,
            json!({"display_name": "Alice", "bio": "Backend engineer", "reminder_hour": 8})
        );
    }

    #[tokio::test]
    async fn a_value_replaces_only_the_field_it_names() {
        let (status, _, stored) = patch(r#"{"bio": "Staff engineer"}"#).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            stored,
            json!({"display_name": "Alice", "bio": "Staff engineer", "reminder_hour": 8})
        );
    }

    #[tokio::test]
    async fn null_clears_the_bio() {
        let (status, reply, stored) = patch(r#"{"bio": null}"#).await;
        assert_eq!(status, StatusCode::OK, "reply: {reply}");
        assert_eq!(
            stored["bio"],
            Value::Null,
            "`\"bio\": null` should clear the bio"
        );
        assert_eq!(
            stored["reminder_hour"], 8,
            "the reminder was not in the patch"
        );
    }

    #[tokio::test]
    async fn null_turns_the_reminder_off() {
        let (status, reply, stored) = patch(r#"{"reminder_hour": null}"#).await;
        assert_eq!(status, StatusCode::OK, "reply: {reply}");
        assert_eq!(
            stored["reminder_hour"],
            Value::Null,
            "`\"reminder_hour\": null` should turn the reminder off"
        );
        assert_eq!(
            stored["bio"], "Backend engineer",
            "the bio was not in the patch"
        );
    }

    #[tokio::test]
    async fn an_hour_out_of_range_is_rejected() {
        let (status, reply, stored) = patch(r#"{"reminder_hour": 24}"#).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "reply: {reply}");
        assert_eq!(stored["reminder_hour"], 8);
    }

    #[tokio::test]
    async fn a_misspelt_field_is_rejected_not_ignored() {
        let (status, reply, stored) = patch(r#"{"reminderHour": null}"#).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "a client that sends `reminderHour` should hear about it, got {reply}"
        );
        assert_eq!(stored["reminder_hour"], 8);
    }

    #[tokio::test]
    async fn the_display_name_can_be_changed_but_not_cleared() {
        let (status, _, stored) = patch(r#"{"display_name": "Al"}"#).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stored["display_name"], "Al");
        let (status, reply, _) = patch(r#"{"display_name": null}"#).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "a display name cannot be null, got {reply}"
        );
    }
hints:
  - "A field can be missing, `null` or a value: three states. `Option<Option<T>>` has three, but plain serde reads `null` as the outer `None`."
  - "`#[serde(default, deserialize_with = \"present\")]` with a function that calls `Option::<T>::deserialize(d)` and wraps the result in `Some` gives `Some(None)` for `null`; `default` gives `None` when the field is missing."
  - "A misspelt field is an unknown field: one container attribute makes serde reject those, and axum's `Json` answers 422."
time_limit_ms: 3000
```

```exercise
id: types-not-dictionaries
title: "Make it idiomatic: from a dictionary walk to types serde checks"
prompt: |
  `parse_new_order` reads the body of `POST /orders` the way it would in Python: into a
  `serde_json::Value`, then key by key. It is careful and every test passes. The reviewer asks for
  the shape this lesson builds: derive `Deserialize` on `NewOrder`, `Sku` and `Delivery`, and let
  the types do the checking.

  - No `serde_json::Value` or `Map`, and no lookups by string key (`.get("...")`).
  - `Sku` deserialises through its existing `TryFrom<String>`, and `quantity` relies on serde's
    support for `NonZeroU32`: no manual `Sku::try_from`, `TryFrom::try_from`, `.try_into()` or
    `NonZeroU32::new` calls after parsing.
  - Unknown fields, a missing `delivery` (standard) and the lowercase delivery names are expressed
    as serde attributes.

  Keep the public API. Done when the tests still pass, clippy is quiet, and none of the patterns
  above remains.
languages: [rust]
starter:
  rust: |
    use std::num::NonZeroU32;

    use serde_json::Value;

    /// A stock-keeping unit: two capital letters, a dash and three digits.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Sku(String);

    impl Sku {
        pub fn as_str(&self) -> &str {
            &self.0
        }
    }

    impl TryFrom<String> for Sku {
        type Error = String;

        fn try_from(s: String) -> Result<Self, Self::Error> {
            let b = s.as_bytes();
            let ok = b.len() == 6
                && b[..2].iter().all(u8::is_ascii_uppercase)
                && b[2] == b'-'
                && b[3..].iter().all(u8::is_ascii_digit);
            if ok {
                Ok(Sku(s))
            } else {
                Err(format!(
                    "invalid sku `{s}`: expected two capital letters, a dash and three digits"
                ))
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Delivery {
        Standard,
        Express,
    }

    #[derive(Debug)]
    pub struct NewOrder {
        pub sku: Sku,
        pub quantity: NonZeroU32,
        /// `"standard"` or `"express"`; standard when left out.
        pub delivery: Delivery,
        pub gift_note: Option<String>,
    }

    const FIELDS: [&str; 4] = ["sku", "quantity", "delivery", "gift_note"];

    /// Parses the body of `POST /orders`.
    pub fn parse_new_order(body: &str) -> Result<NewOrder, String> {
        let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
        let obj = v.as_object().ok_or("expected a JSON object")?;
        if let Some(key) = obj.keys().find(|k| !FIELDS.contains(&k.as_str())) {
            return Err(format!("unknown field `{key}`"));
        }
        let sku = obj
            .get("sku")
            .and_then(Value::as_str)
            .ok_or("missing or invalid field `sku`")?;
        let sku = Sku::try_from(sku.to_string())?;
        let quantity = obj
            .get("quantity")
            .and_then(Value::as_u64)
            .and_then(|q| u32::try_from(q).ok())
            .and_then(NonZeroU32::new)
            .ok_or("`quantity` must be a whole number from 1")?;
        let delivery = match obj.get("delivery") {
            None => Delivery::Standard,
            Some(Value::String(s)) if s == "standard" => Delivery::Standard,
            Some(Value::String(s)) if s == "express" => Delivery::Express,
            Some(other) => return Err(format!("unknown delivery {other}")),
        };
        let gift_note = match obj.get("gift_note") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err("`gift_note` must be a string".to_string()),
        };
        Ok(NewOrder {
            sku,
            quantity,
            delivery,
            gift_note,
        })
    }
test_file:
  rust: |
    use exercise::*;

    fn parse(body: &str) -> Result<NewOrder, String> {
        parse_new_order(body)
    }

    fn rejected(body: &str) -> String {
        match parse(body) {
            Ok(order) => panic!("expected {body} to be rejected, got {order:?}"),
            Err(e) => e,
        }
    }

    #[test]
    fn a_valid_order_parses() {
        let order = parse(
            r#"{"sku": "AB-123", "quantity": 2, "delivery": "express", "gift_note": "Happy birthday"}"#,
        )
        .expect("a valid order should parse");
        assert_eq!(order.sku.as_str(), "AB-123");
        assert_eq!(order.quantity.get(), 2);
        assert_eq!(order.delivery, Delivery::Express);
        assert_eq!(order.gift_note.as_deref(), Some("Happy birthday"));
    }

    #[test]
    fn delivery_defaults_to_standard_and_the_note_is_optional() {
        let order = parse(r#"{"sku": "AB-123", "quantity": 1}"#).expect("a minimal order should parse");
        assert_eq!(order.delivery, Delivery::Standard);
        assert_eq!(order.gift_note, None);
    }

    #[test]
    fn an_unknown_field_is_rejected_by_name() {
        let err = rejected(r#"{"sku": "AB-123", "quantity": 1, "giftNote": "hi"}"#);
        assert!(
            err.contains("giftNote"),
            "the error should name the field, got: {err}"
        );
    }

    #[test]
    fn a_malformed_sku_is_rejected_with_the_reason() {
        let err = rejected(r#"{"sku": "ab-12", "quantity": 1}"#);
        assert!(
            err.contains("invalid sku"),
            "the error should say why, got: {err}"
        );
    }

    #[test]
    fn quantity_zero_is_rejected() {
        rejected(r#"{"sku": "AB-123", "quantity": 0}"#);
    }

    #[test]
    fn a_quantity_too_large_for_u32_is_rejected_not_truncated() {
        rejected(r#"{"sku": "AB-123", "quantity": 4294967297}"#);
    }

    #[test]
    fn a_quantity_given_as_a_string_is_rejected() {
        rejected(r#"{"sku": "AB-123", "quantity": "2"}"#);
    }

    #[test]
    fn an_unknown_delivery_is_rejected() {
        rejected(r#"{"sku": "AB-123", "quantity": 1, "delivery": "overnight"}"#);
    }

    #[test]
    fn a_gift_note_that_is_not_a_string_is_rejected() {
        rejected(r#"{"sku": "AB-123", "quantity": 1, "gift_note": 42}"#);
    }
forbid:
  - pattern: '\bValue\b'
    message: "Deserialise into `NewOrder` directly; `serde_json::Value` is the dictionary this exercise replaces."
  - pattern: '\bMap\b|\.get\(\s*"'
    message: "No lookups by string key: the struct's field names are the keys."
  - pattern: '\bSku::try_from\b|\bTryFrom::try_from\b|\.try_into\(\)|\bNonZeroU32::new\b'
    message: "Let serde do the conversion: `#[serde(try_from = \"String\")]` on `Sku`, and `NonZeroU32` already rejects zero."
hints:
  - "`#[serde(deny_unknown_fields)]` on `NewOrder` rejects `giftNote` with an error that names it."
  - "`#[serde(try_from = \"String\")]` on `Sku` makes serde read a string and call your `TryFrom<String>`; its error message becomes serde's."
  - "`#[serde(rename_all = \"lowercase\")]` on `Delivery`, `#[derive(Default)]` with `#[default]` on `Standard`, and `#[serde(default)]` on the field."
time_limit_ms: 3000
```

## Senior signals

- You treat a type's derived serde shape as its schema and its public contract: renames, representations and `skip_serializing_if` are API changes.
- You can explain serde's data model in one breath, and why that makes errors say "expected u32" and makes unknown fields detectable.
- You reach for internally tagged enums in JSON APIs and can say what untagged costs: buffering, the first match wins, and an error that names nothing.
- You model PATCH bodies with three states, and you know `Option<Option<T>>` needs `default` and a `deserialize_with` to get there.
- You deserialise into types that cannot be invalid (`try_from`, `NonZeroU32`, enums) and use `validator` or `garde` for endpoint rules, and you can say which is which.
- You send 64-bit ids as strings and money as integer minor units, and can show what `JSON.parse` does to 2^53 + 1.
- You borrow with `Cow` and `#[serde(borrow)]` where parsing is hot, know `&str` fails on escapes and why axum requires `DeserializeOwned`, and have measured the difference.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```rust
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct Patch {
        bio: Option<Option<String>>,
    }

    fn main() {
        let p: Patch = serde_json::from_str(r#"{"bio": null}"#).unwrap();
        println!("{:?}", p.bio);
    }
    ```
  options: ["`Some(Some(\"null\"))`, since null is read as a string", "`None`, since the outer `Option` reads `null` as absent", "`Some(None)`, since the field was present with a null value", "It panics: `null` is not valid for a nested `Option`"]
  answer: 1
  explanation: >-
    Option's Deserialize maps null to None, and that happens at the outer level, so a present null and a missing field are indistinguishable. Getting Some(None) needs #[serde(default, deserialize_with = ...)] with a function that deserialises Option<T> and wraps it in Some, as this app's present function does. Nothing panics: null is valid for any Option.
- q: |-
    What happens when this runs?

    ```rust
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct Line<'a> {
        name: &'a str,
    }

    fn main() {
        let json = r#"{"name": "Blue \"Classic\" mug"}"#;
        println!("{:?}", serde_json::from_str::<Line>(json).map(|l| l.name));
    }
    ```
  options: ["It prints `Ok` after serde allocates a copy without the escapes", "It prints an `Err`: an escaped string cannot be a borrowed `&str`", "It prints `Ok(\"Blue \\\"Classic\\\" mug\")` with the escapes kept", "It does not compile, since `&str` fields need `#[serde(borrow)]`"]
  answer: 1
  explanation: >-
    A &str must point into the input, but the unescaped text (with plain quotes) does not exist there, so serde_json reports "invalid type: string ..., expected a borrowed string". &str fields borrow without any attribute; Cow<'a, str> with #[serde(borrow)] would borrow when it can and allocate here. serde never returns the raw escaped text as the value.
- q: >-
    A Rust service returns {"id": 9007199254740993} to a web app, which reads it with JSON.parse and sends it back in a later request. What does the server receive?
  options: ["9007199254740993, because JSON numbers are arbitrary precision", "The string \"9007199254740993\", since JavaScript converts large numbers", "An error, because JSON.parse rejects integers above 2^53", "9007199254740992, a different id, with no error anywhere"]
  answer: 3
  explanation: >-
    JavaScript numbers are IEEE doubles, exact only up to 2^53, so JSON.parse rounds silently to the nearest representable value, 9007199254740992, and the client later sends that back. The JSON text itself is fine; the reader is the problem. Serialise such ids as strings.
- q: |-
    Reviewing an event consumer, which change do you ask for?

    ```rust
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Event {
        Shipped { order_id: u64, tracking: String },
        Refunded { order_id: u64, amount_cents: u64 },
        Cancelled { order_id: u64 },
    }
    ```
  options: ["Swap `Shipped` and `Cancelled`, so the smallest variant is tried first", "Make it `#[serde(tag = \"type\")]`, so the tag picks the variant", "Nothing: untagged is the fastest of the four representations", "Add `deny_unknown_fields`, so a refund cannot be read as a cancellation"]
  answer: 1
  explanation: >-
    Untagged tries variants in order, so a refund whose amount_cents is malformed may still match Cancelled (which only needs order_id), and an unknown event fails with "did not match any variant" and no detail. An internally tagged enum chooses the variant by name and reports precise errors. Reordering only changes which wrong match you get, and untagged was the slowest representation measured here.
- q: >-
    A public JSON API renames a response field from `customer` to `customer_id` in the Rust struct, with no serde attribute. Which statement is right?
  options: ["It is a breaking change: the JSON key changes with the field name", "It is safe, because serde accepts both names for one release", "It is safe as long as `rename_all` is set on the struct", "It is breaking only for clients that use `deny_unknown_fields`"]
  answer: 0
  explanation: >-
    The derived shape is the wire contract, so the key clients read changes and every client looking for customer breaks. alias only affects deserialisation and must be written explicitly; rename_all changes the casing, not the name. Keep the old key with #[serde(rename = "customer")], or add the new one alongside during a migration.
```
