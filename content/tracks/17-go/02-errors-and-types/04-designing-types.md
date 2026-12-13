---
slug: designing-types
title: "Designing types: enums, constructors and the limits of Go's type system"
description: Make Go types hard to misuse within what the language can enforce, with iota enumerations that parse at the boundary, sealed interfaces, newtypes, validating constructors over unexported fields, and struct tags, and know exactly where Go stops short of Rust and what fills the gap.
minutes: 50
difficulty: medium
tags: [go, golang, types, enums, iota, struct-tags, json, constructors, api-design, languages]
---
A Python order model with the safety nets a careful Python team uses:

```python
class Status(str, Enum):
    PENDING = "pending"
    PAID = "paid"
    SHIPPED = "shipped"
    CANCELLED = "cancelled"


@dataclass
class Order:
    id: int
    status: Status
    email: str
    total: Decimal
    shipped_at: datetime | None = None
    meta: dict[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        if "@" not in self.email:
            raise ValueError(f"invalid email: {self.email!r}")
```

`Status("shiped")` raises `ValueError`, and `__post_init__` runs on every construction, so a bad `Order` cannot exist for long. Go has neither: no enum type and no constructor the language calls for you. The first-month port keeps the shape and loses both nets:

```go
// Order is ported from a Python dataclass.
type Order struct {
	ID        int64
	Status    string // "pending", "paid", "shipped" or "cancelled"
	Email     string
	Total     float64
	Shipped   bool
	ShippedAt *time.Time
	Meta      map[string]any
}

// Validate checks the order. Call it before saving.
func (o *Order) Validate() error {
	if o.Email == "" {
		return errors.New("email is required")
	}
	if o.Shipped && o.ShippedAt == nil {
		return errors.New("shipped order without a ship date")
	}
	return nil
}

// Refundable reports whether the customer can get their money back.
func Refundable(o Order) bool {
	return o.Status == "paid" || o.Status == "canceled"
}
```

Decoding a cancelled order, adding a second line item, then decoding an order from a client with a typo:

```text
decoded: <nil> refundable: false total: 0.30000000000000004
decoded: <nil> status: shiped
```

A cancelled order is not refundable because the code says `"canceled"`, the total is not 30 cents, and `"shiped"` went in without complaint. The review:

1. **`Status string` is an enumeration the compiler cannot see.** A misspelt literal compiles, and any string decodes.
2. **`Total float64` is money in binary floating point.**
3. **`Shipped bool` and `ShippedAt *time.Time` are two sources of truth** for one fact, and `Validate` exists to referee them.
4. **`Meta map[string]any` is a bag** whose every read is a type assertion that can fail at run time.
5. **`Validate` is a method nobody has to call.** `json.Unmarshal` does not call it, and with exported fields any package can build or change an `Order` without it.

The Rust lesson on [making illegal states unrepresentable](/learn/rust/errors-and-types/make-illegal-states-unrepresentable) fixes this model with enums whose variants carry data, an exhaustive `match`, newtypes and parsing constructors behind module privacy. Go has defined types, constants, interfaces and package privacy, and no sum types and no exhaustive `switch`. This lesson is how Go engineers make types hard to misuse with those tools, and where the gap stays open.

## Enumerations: a defined type and `iota`

```go
// Status is where an order is in its life. The zero value means the status
// was never set; ParseStatus never returns it without an error.
type Status int

const (
	StatusUnknown   Status = iota // unknown
	StatusPending                 // pending
	StatusPaid                    // paid
	StatusShipped                 // shipped
	StatusCancelled               // cancelled
)
```

`Status` is a *defined type*: its underlying type is `int`, but a `Status` is not an `int`, and a function taking a `Status` will not accept a `Region`. Inside a `const` block `iota` is the index of the constant specification, starting at 0, and a specification with no type and no expression repeats the previous one, so `StatusPending` is `Status(1)`, `StatusPaid` `Status(2)`, and so on. The comments at the end of each line are for `stringer`, below.

### What the zero value means

Every variable starts at zero, so a `Status` nobody set is `Status(0)`, and so is a `Status` field in a JSON object that had no `status` key. If `0` is `StatusPending`, an order with no status is pending, silently. The style guides agree that zero must not quietly be a real state, and put the fix differently:

- **Uber's style guide** (one company's conventions), "Start Enums at One": since variables default to 0, you should usually start enums at a non-zero value, `iota + 1`; use the zero only when it is the desirable default, as in its `LogToStdout` example.
- **The same guide's "Avoid Naked Parameters"** shows the other fix, an explicit `UnknownRegion Region = iota`.
- **The Protocol Buffers style guide**, which governs the enums generated into Go from `.proto` files, asks for the first value to be a zero value with the suffix `_UNSPECIFIED` or `_UNKNOWN`.
- **Google's Go style guide** has no rule on it; its decisions page uses `iota` only to illustrate constant names.

At run time `iota + 1` and an explicit `Unknown` are the same: zero is not a valid value. The difference is that the explicit constant gives zero a name you can print, switch on and check for. This course names it, as above, whenever the value crosses a boundary (JSON, a database, an RPC), where "absent" must be detectable. Use zero for a real value only when a missing value should mean exactly that value: a log destination that defaults to standard output, yes; an order status, never.

### `String`, generated

`fmt` prints a `Status` as `2` unless it has a `String` method. Writing the switch by hand is how names drift from constants; the Go team's `stringer` generates it. Running `stringer -type=Status -linecomment`, usually from a `//go:generate` line above the type, writes `status_string.go`:

```text
// Code generated by "stringer -type=Status -linecomment"; DO NOT EDIT.

package order

import "strconv"

func _() {
	// An "invalid array index" compiler error signifies that the constant values have changed.
	// Re-run the stringer command to generate them again.
	var x [1]struct{}
	_ = x[StatusUnknown-0]
	_ = x[StatusPending-1]
	_ = x[StatusPaid-2]
	_ = x[StatusShipped-3]
	_ = x[StatusCancelled-4]
}

const _Status_name = "unknownpendingpaidshippedcancelled"

var _Status_index = [...]uint8{0, 7, 14, 18, 25, 34}
```

(Trimmed: the `String` method, which slices `_Status_name` and prints out-of-range values as `Status(42)`.) The function `_` is a compile-time check worth knowing: `x` has one element, so `x[StatusPaid-2]` compiles only while `StatusPaid` is 2. Insert a constant above it and the build fails until someone re-runs the generator. `-linecomment` takes each name from its line comment, so the printed name is the wire name.

## At the boundary: parse, and refuse what you cannot name

A defined type is not a closed set. `Status(42)` is a legal conversion, the untyped constant in `var s Status = 42` converts silently, and `encoding/json` will happily decode `7` into an integer enum (the first quiz question shows it). The compiler stops `Region`-for-`Status` mix-ups and nothing more. So the values are checked where they enter, with one parser that everything else uses:

```go
// ParseStatus is the one place where text becomes a Status.
func ParseStatus(s string) (Status, error) {
	for st := StatusPending; st <= StatusCancelled; st++ {
		if st.String() == s {
			return st, nil
		}
	}
	return StatusUnknown, fmt.Errorf("unknown order status %q", s)
}

// MarshalText writes the status's name, and refuses a value that is not one.
func (s Status) MarshalText() ([]byte, error) {
	if s < StatusPending || s > StatusCancelled {
		return nil, fmt.Errorf("invalid order status %d", int(s))
	}
	return []byte(s.String()), nil
}

// UnmarshalText parses a name, so JSON can only produce a known status.
func (s *Status) UnmarshalText(text []byte) error {
	st, err := ParseStatus(string(text))
	if err != nil {
		return err
	}
	*s = st
	return nil
}
```

`encoding/json` calls `UnmarshalText` for a JSON string when the type (or its pointer) implements `encoding.TextUnmarshaler`, and `MarshalText` when encoding; so do `encoding/xml`, `flag.TextVar` and most configuration libraries. The program's output, decoding `"cancelled"`, then `"canceled"`, then an order with no status, then printing and encoding a forged `Status(42)`:

```text
cancelled true <nil>
unknown order status "canceled"
unknown <nil>
Status(42)
json: error calling MarshalText for type *main.Status: invalid order status 42
```

Line three is the hole a parser cannot close: for a key that is absent, `UnmarshalText` never runs, and the field keeps its zero value. That is why zero must be invalid and named. The function that decodes an order checks for `StatusUnknown` after `json.Unmarshal` returns (the first exercise is exactly this).

Integer or string as the underlying type? Both are common; the boundary code is what matters.

| | `type Status int` with `iota` | `type Status string` |
|---|---|---|
| JSON without `MarshalText` | A number, whose meaning changes if someone inserts a constant | The string, readable in logs and other languages |
| Decoding an unknown value | Accepted without an `UnmarshalText` that checks | Accepted without an `UnmarshalText` that checks |
| Zero value | `0`; name it | `""`; name it or treat it as unset |
| Ordering, arrays indexed by status | Natural | Needs a separate rank |
| Size, comparison | 8 bytes, integer compare | 16-byte header, string compare |

Pick `string` when the wire value is the identity and several services share it; pick `int` when the code ranks or indexes by it. Never let an `iota` number reach a database or a wire format: store and send the name.

## No exhaustive `switch`: what Go does instead

Rust's compiler rejects a `match` that misses a variant. Go's `switch` has no such check, by design: a `switch` without a matching case does nothing. The idiom is a `default` that refuses the value it did not expect:

```go
// Refundable reports whether an order in this status can be refunded.
func (s Status) Refundable() bool {
	switch s {
	case StatusPaid, StatusCancelled:
		return true
	case StatusPending, StatusShipped:
		return false
	default:
		panic(fmt.Sprintf("Refundable: unexpected order status %v", s))
	}
}
```

Panic or error? Panic when the value can only be wrong through a bug inside the package, because every way in goes through `ParseStatus`; return an error when it can come from outside. Either way the unexpected value is in the message, so the first occurrence in production names the missing case instead of computing a wrong answer.

The check Rust does at compile time exists in Go as a third-party analyzer, [`exhaustive`](https://pkg.go.dev/github.com/nishanths/exhaustive), which golangci-lint packages. It is not part of `go vet` or staticcheck, and not available in this course's exercise sandbox. Six months later, with `StatusReturned` and a `Wallet` payment method (next section) added and the switches untouched, version 0.18.0 reports:

```text
$ exhaustive -check switch,typeswitch .
exhaustive_demo.go:21:2: missing cases in expression switch: StatusUnknown, StatusReturned
exhaustive_demo.go:45:2: missing cases in type switch: *Card, *Voucher, Wallet, *Wallet
```

(Paths shortened.) It counts `StatusUnknown` too; list it with the panic, or pass `-constignore`. Teams that keep domain enums in Go turn it on in CI, and it is the nearest thing Go has to `E0004`.

## Sum types: the sealed interface

When the variants carry different data, as Rust's `enum` variants do, Go's answer is an interface with an unexported method:

```go
// Method is how an order was paid: a Card, a BankTransfer or a Voucher.
// The unexported method seals the interface: no other package can add a
// variant, because no other package can implement isMethod.
type Method interface {
	isMethod()
}

type Card struct{ Last4 string }

type BankTransfer struct{ IBAN string }

type Voucher struct {
	Code  string
	Cents int64
}

func (Card) isMethod()         {}
func (BankTransfer) isMethod() {}
func (Voucher) isMethod()      {}

// Describe names the payment method for a receipt.
func Describe(m Method) (string, error) {
	switch m := m.(type) {
	case Card:
		return "card ending " + m.Last4, nil
	case BankTransfer:
		return "transfer from " + m.IBAN[:4] + "…", nil
	case Voucher:
		return fmt.Sprintf("voucher %s (%d.%02d)", m.Code, m.Cents/100, m.Cents%100), nil
	default:
		return "", fmt.Errorf("unexpected payment method %T", m)
	}
}
```

```text
card ending 4242
voucher WELCOME (5.00)
error: unexpected payment method <nil>
error: unexpected payment method *main.Card
```

What it buys: a value of type `Method` holds one of a known set of types, each with only its own fields, and no other package can declare a new variant, because it cannot write a method named `isMethod` that satisfies an interface from this package. `go/ast` is the standard library's model: `Expr` and `Stmt` have unexported marker methods, so only the package's node types are expressions.

What it lacks, compared with the Rust lesson's `enum`, the output shows:

- **No exhaustiveness.** The type switch needs a `default`, and only an analyzer notices a missing variant.
- **`nil` is a variant nobody declared.** A zero `Method` is `nil` and reaches `default`.
- **Pointers sneak in.** Value-receiver marker methods are also in `*Card`'s method set, so `&Card{}` is a `Method` and misses `case Card`. Choose one form and define the markers on it: `go/ast` uses pointer receivers, so only `*BadExpr` and friends are expressions.
- **Embedding reopens the set.** Another package can declare `struct{ Card }` and inherit `isMethod`. The seal keeps out accidents, not determined callers.

This is enough when the variants are few, the switches are few and live in the same package, and tests cover each variant. It is not enough for a large state machine whose every transition depends on the variant; there, Go code keeps the state in one struct with a status enum and guards transitions in methods, and the gap shows as tests the Rust version would not need.

## Avoiding `any`

`any` is right where the set of types is genuinely open and the code does not depend on which it gets: `fmt.Println(args ...any)`, `json.Marshal(v any)`, a test helper printing a value. It is wrong where the code then asks which type it got. `Meta map[string]any` decoded from JSON shows why:

```go
	payload := []byte(`{"order_id": 9007199254740993, "gift": true}`)

	var loose map[string]any
	_ = json.Unmarshal(payload, &loose)
	id, ok := loose["order_id"].(int64) // every read is an assertion
	fmt.Println(id, ok, loose["order_id"])
	fmt.Printf("%.0f\n", loose["order_id"].(float64))

	var typed Meta
	_ = json.Unmarshal(payload, &typed)
	fmt.Println(typed.OrderID)
```

```text
0 false 9.007199254740992e+15
9007199254740992
9007199254740993
```

Decoded into `any`, every JSON number becomes a `float64`, so the assertion to `int64` fails and the ID, above 2^53, has already lost its last digit. Decoded into a struct, it is exact. A reviewer asks for one of three replacements:

| Instead of `any` | Use | When |
|---|---|---|
| A bag of known keys | A struct with those fields | The shape is known; most "metadata" is |
| A value whose behaviour you call | A small interface | The callee needs methods, not a type |
| The same code over several types | A type parameter ([generics in practice](/learn/go/errors-and-types/generics-in-practice)) | The code is identical per type |

What remains for `any` is plumbing: values passed through to `fmt`, `encoding/json` or `slog` without inspection, and the rare truly heterogeneous container, with the type switch that consumes it next to the code that fills it.

## Newtypes: identifiers and units

```go fails
package main

import "fmt"

type UserID int64

type OrderID int64

// Refund refunds an order on behalf of the user who asked for it.
func Refund(order OrderID, requestedBy UserID) {
	fmt.Println("refunding order", order, "for user", requestedBy)
}

func main() {
	user, order := UserID(7), OrderID(42)
	Refund(user, order)
}
```

```text
./ids.fails.go:16:9: cannot use user (variable of int64 type UserID) as OrderID value in argument to Refund
./ids.fails.go:16:15: cannot use order (variable of int64 type OrderID) as UserID value in argument to Refund
```

With two `int64` parameters this call compiles and refunds order 7 on behalf of user 42. Defined types cost nothing at run time (a `UserID` is an `int64` in memory) and the compiler now refuses the swap. `time.Duration` is the standard library's example: `type Duration int64`, with typed constants `time.Second` and `time.Millisecond`, so `time.Sleep(5 * time.Second)` says its unit, and a function taking an `int` of seconds is what Uber's guide, "Use `time.Duration` for periods of time", tells you to replace.

The gap is untyped constants. A constant has no type until it needs one, so it converts to any defined type it fits:

```go
func main() {
	Refund(7, 42) // untyped constants convert silently: order 7, user 42

	user := UserID(7)
	Refund(OrderID(user), 42) // an explicit conversion is always allowed

	time.Sleep(5) // an untyped 5 becomes 5ns, not 5s
}
```

All three lines compile. `Refund(7, 42)` swaps the arguments the type was meant to protect; `OrderID(user)` is an explicit conversion, which Go always allows between types with the same underlying type; and `time.Sleep(5)` sleeps five nanoseconds. Only the last one draws a warning:

```text
$ staticcheck .
ids.go:23:13: sleeping for 5 nanoseconds is probably a bug; be explicit if it isn't (SA1004)
```

So defined types catch the mistakes made with variables, which is where most of them are, and not the ones made with literals or deliberate conversions. Rust's newtype has neither gap: `UserId(7)` must be written.

## Constructors that validate, and the zero value they cannot prevent

A type with unexported fields can only be built field by field inside its own package. Give it one exported constructor that checks, and every value made elsewhere has passed the check:

```go
// Email is a trimmed, lowercased address with one @, a non-empty local part
// and a dotted domain. Outside this package, ParseEmail is the only way to
// get one that is not the zero Email, which IsZero reports.
type Email struct {
	addr string
}

// ParseEmail is the only check; everything that holds an Email can rely on it.
func ParseEmail(s string) (Email, error) {
	addr := strings.ToLower(strings.TrimSpace(s))
	local, domain, ok := strings.Cut(addr, "@")
	if !ok || local == "" || strings.Contains(domain, "@") ||
		!strings.Contains(domain, ".") || strings.HasPrefix(domain, ".") || strings.HasSuffix(domain, ".") {
		return Email{}, fmt.Errorf("not an email address: %q", s)
	}
	return Email{addr: addr}, nil
}

func (e Email) String() string { return e.addr }

// IsZero reports whether e is the zero Email, which holds no address.
func (e Email) IsZero() bool { return e.addr == "" }

// Domain cannot fail: parsing guaranteed exactly one @.
func (e Email) Domain() string {
	_, domain, _ := strings.Cut(e.addr, "@")
	return domain
}
```

Code in another package cannot write `Email{addr: "no-at-sign"}`: the field is unexported, and the composite literal does not compile there. `Domain` needs no error return, because parsing already proved the `@` is there; that is Alexis King's "parse, don't validate", which the Rust lesson covers in depth, in its Go form: `ParseX(string) (X, error)` returning a type whose methods rely on what parsing learned. The standard library is full of them: `time.ParseDuration`, `url.Parse`, `netip.ParseAddr`, `strconv.Atoi`. The constructor patterns themselves (`New` functions, functional options) are in [composition over inheritance](/learn/go/the-go-way/composition-over-inheritance).

One value escapes every constructor: the zero value. `var e Email` and `Email{}` compile in every package. Rust can forbid constructing a type outside its module; Go cannot. APIs cope in three ways:

- **Make the zero value detectable** with an `IsZero` or `IsValid` method and refuse it where it matters. `netip.Addr` is the model; the program's output shows it beside `Email`:

  ```text
  ada@example.com example.com <nil>
  not an email address: "ada@example"
  "" true
  false invalid IP
  false ParseAddr("10.0.0.300"): IPv4 field has value >255
  ```

- **Make the zero value useful**, the Go proverb, when a sensible default exists (`sync.Mutex`, `bytes.Buffer`). For an email address there is none.
- **Return a pointer or an interface**, so the zero is `nil` and a nil check is the validity check. This costs an allocation and a nil dereference risk, and suits types that are pointers anyway.

And the JSON boundary again: an `Email` field in a request struct is decoded by reflection, which cannot set unexported fields; give `Email` an `UnmarshalText` that calls `ParseEmail`, as `Status` has, and decoding cannot bypass the check, the job `#[serde(try_from)]` does in Rust.

## Struct tags: a stringly typed API

A struct tag is a string literal after a field's type. The compiler stores it and does nothing else; packages read it at run time through `reflect`, by convention as space-separated `key:"value"` pairs that `reflect.StructTag.Get` parses. The `json` conventions, in one struct:

```go
// LineItem is the JSON the orders API sends and receives.
type LineItem struct {
	SKU       int64     `json:"sku,string"`         // JavaScript cannot hold every int64: send it quoted
	Qty       int       `json:"qty,omitempty"`      // trap: a real 0 disappears
	Note      string    `json:"note,omitempty"`     // fine: "" means "no note"
	Added     time.Time `json:"added,omitempty"`    // trap: a struct is never "empty"
	Refunded  time.Time `json:"refunded,omitzero"`  // Go 1.24: omitted when IsZero
	CostCents int64     `json:"-"`                  // never on the wire
	Discount  *int      `json:"discount,omitempty"` // nil: not given; 0: no discount
}
```

```text
{"sku":"9007199254740993","added":"0001-01-01T00:00:00Z"}
"json:\"qty,omitempty\"" -> "qty,omitempty"
```

- **The name** fixes the wire contract, so renaming a Go field cannot rename the JSON key. Uber's "Use field tags in marshaled structs" asks for a tag on every marshaled field for that reason.
- **`omitempty`** omits `false`, `0`, a nil pointer or interface, and empty arrays, slices, maps and strings, by the `encoding/json` documentation. Two traps follow. `Qty: 0` disappeared, so a client cannot tell "zero in stock" from "field not sent". And `Added`, a `time.Time`, is a struct, never "empty", so the zero time went out as `0001-01-01T00:00:00Z`.
- **`omitzero`** (Go 1.24) omits a value that is zero, using its `IsZero() bool` method if it has one, so `Refunded` was left out. It is what most `omitempty` tags on structs meant. Since Go 1.26 `go fix` has an `omitzero` modernizer; on this file it chose the behaviour-preserving edit, deleting the `omitempty` that had no effect, and reported the other option: `fix: omitzero: ignoring alternative fix "Replace omitempty with omitzero (behavior change)"`.
- **`-`** keeps a field off the wire entirely; **`string`** sends a number as a JSON string, which matters for 64-bit IDs that JavaScript's 53-bit integers would round.
- **A pointer** with `omitempty`, like `Discount *int`, is the tool when absence and zero must differ.

Go 1.27 runs `encoding/json` on the new `encoding/json/v2` implementation with the v1 behaviour kept through options; on this machine the old semantics held (case-insensitive key matching, the last duplicate key winning), and everything in this section was run on it.

Because tags are strings, the compiler checks none of this. `go vet`'s `structtag` check catches syntax and duplicates, and nothing catches a misspelt option:

```go
type Customer struct {
	ID    int64  `json:id`
	Name  string `json:"name"`
	Email string `json:"name"`
	Plan  string `json:"plan,omitmepty"`
}
```

```text
$ go vet .
badtag.go:9:2: struct field tag `json:id` not compatible with reflect.StructTag.Get: bad syntax for struct tag value
badtag.go:11:2: struct field Email repeats json tag "name" also at badtag.go:10
```

Encoded anyway, a customer came out as `{"ID":1,"plan":""}`: the malformed tag fell back to the field name, both fields named `name` were dropped without an error, and `omitmepty` was ignored. Treat a tag as API: test the encoded form of every wire type, as the first exercise does.

## Struct design details reviewers flag

**Pointer or value fields, and what `nil` means.** `ShippedAt *time.Time` says "nil means not shipped", and `Shipped bool` beside it says the same thing again; the two disagree eventually. Prefer one field whose zero value means "absent" (`time.Time` with `IsZero`, serialised with `omitzero`). Use a pointer only when the zero value is itself meaningful and must be told apart from "not given", as a quantity of 0 must. A pointer field also makes every copy of the struct share the pointee.

**Booleans that should be an enum.** `Shipped`, `Cancelled` and `Refunded` as three `bool`s allow eight combinations for four states; a `Status` allows the four. Uber's "Avoid Naked Parameters" makes the same argument for parameters: a custom type instead of `bool` reads at the call site and leaves room for a third state.

**Embedding for convenience.** Embedding `sync.Mutex` in an exported struct exports `Lock` and `Unlock`; embedding a client exports its whole method set as yours, forever. Uber's "Avoid Embedding Types in Public Structs" says embedded types leak implementation details and inhibit type evolution. Embed in unexported types, or write the delegating methods you mean to support.

**Field order and padding.** Each field is aligned to its size, so a `bool` before an `int64` costs seven bytes of padding:

```go
// Event in the order its fields were thought of.
type Event struct {
	Deleted  bool
	ID       int64
	Archived bool
	Score    float64
	Pinned   bool
	Count    int32
}

// PackedEvent has the same fields, largest alignment first.
type PackedEvent struct {
	ID       int64
	Score    float64
	Count    int32
	Deleted  bool
	Archived bool
	Pinned   bool
}
```

```text
40 24
8 24 36
40 MB vs 24 MB for a million
```

The `fieldalignment` analyzer in `golang.org/x/tools` (not part of `go vet`) adds the cost on the heap:

```text
layout.go:9:12: Event has size 40 (allocator size class 48) but the optimal size is 24 leading to a waste of 24 bytes (50%)
```

(Path shortened.) It matters for types held by the million in slices, caches or hot loops, where it is memory and cache lines. For a configuration struct, order fields for the reader.

**Comparability.** A struct whose fields are all comparable is comparable, field by field, and can be a map key: `map[struct{ Region string; Day time.Weekday }]int` needs no string concatenation. One slice field ends that:

```go fails
package main

import "fmt"

// Filter is what a report is grouped by.
type Filter struct {
	Region string
	Tags   []string
}

func main() {
	counts := map[Filter]int{}
	counts[Filter{Region: "eu"}]++
	fmt.Println(counts)
}
```

```text
./mapkey.fails.go:12:16: invalid map key type Filter
```

Adding a slice or map field to a type that callers use as a key is a breaking change; so is adding one to a type compared with `==`.

**Copying a struct that contains a mutex.** A value receiver copies the struct, mutex included, so each call locks its own copy:

```go
// Counter counts events from many goroutines.
type Counter struct {
	mu sync.Mutex
	n  map[string]int
}

// Inc has a value receiver, so it locks a copy of the mutex: no protection.
func (c Counter) Inc(key string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.n[key]++
}
```

```text
$ go vet .
copylock.go:15:9: Inc passes lock by value: shop.Counter contains sync.Mutex
```

Google's decisions, "Copying", generalise it: do not copy a value of type `T` if its methods are associated with the pointer type `*T`. [Sharing memory safely](/learn/go/concurrency/sharing-memory-safely) covers what the copy does to the program.

## `time.Time` and money

**`time.Time`.** Use it for instants and `time.Duration` for spans, never integers with a unit in someone's head. Compare with `Equal`, not `==`: a `Time` carries a location and, when it came from `time.Now`, a monotonic clock reading, and `==` compares those too. The same instant, compared both ways, and then two sums of money:

```go
	t := time.Now()
	stored := t.Round(0) // what survives a round trip through a database: no monotonic reading
	fmt.Println(t == stored, t.Equal(stored))

	utc := t.UTC()
	fmt.Println(t == utc, t.Equal(utc))

	ten, twenty := 0.1, 0.2 // dollars as float64
	fmt.Println(ten+twenty, ten+twenty == 0.3)
	var a, b int64 = 10, 20 // cents as integers
	fmt.Println(a+b, a+b == 30)
```

```text
false true
false true
0.30000000000000004 false
30 true
```

`Round(0)` strips the monotonic reading, which is what a value read back from a database lacks, and `UTC()` changes only the location; `==` calls both different instants. Store instants in UTC, convert to a location only to display them, and let `time.Time` and `time.Duration` cross every boundary that supports them (Uber's guide lists JSON, flags and SQL).

**Money.** Binary floating point cannot represent 0.1, so sums drift and equality fails. Keep amounts as integers in the currency's minor unit, in a defined type (`type Cents int64`), with the currency beside it when there is more than one; use a decimal package where rates and taxes need fractional precision; and decide rounding in one function, including how to split 100 cents three ways.

## Go and Rust, side by side

| Goal | Rust enforces with | Go gets there with | What Go loses |
|---|---|---|---|
| A closed set of states | `enum`, exhaustive `match` | Defined type and constants, `default` that refuses, the `exhaustive` analyzer | Compile-time exhaustiveness; conversions such as `Status(42)` |
| Variants carrying different data | `enum` with fields | Sealed interface and type switch | Exhaustiveness; `nil` and pointer variants |
| Identifiers that cannot be swapped | Newtype struct | Defined type | Untyped constants convert silently |
| Only valid values exist | Private fields, `TryFrom`/`FromStr` | Unexported fields, `ParseX` | The zero value is always constructible |
| Decoding cannot bypass the parser | `#[serde(try_from)]` | `UnmarshalText` or `UnmarshalJSON` | Nothing, once written; forgetting it is silent |

Go's approach is enough where values enter through a few boundaries that parse, the variants are few, and tests exercise every case: most service code. It is not enough where the type itself is the logic (a state machine with a dozen states and data per state, a protocol), and that is where Go code needs the analyzer in CI, a test per transition, and reviewers who ask for them.

## When to break the rule

- **Wire and storage types.** A request DTO or a generated protobuf struct has exported fields and no constructor; keep it dumb and parse it into domain types in one function.
- **A package-private helper.** A `string` constant compared in one file is fine until a second package needs it.
- **Plumbing.** `any` in logging, formatting and generic encoders is the right type.
- **Small structs.** Reorder fields for size only when there are many of them.

## How it fails in production

**Refunds stop for cancelled orders, and no error is logged.** Symptom: support tickets, not alerts. Diagnosis: a status compared as a string literal with a spelling the data never contains (`"canceled"`); a search for string literals compared with the status field finds it. Fix: a `Status` type whose constants are the only spellings, `UnmarshalText` that rejects unknown names, and a `switch` whose `default` panics with the value.

**After a deploy, old orders show the wrong status.** Symptom: orders paid last month now read as shipped. Diagnosis: someone inserted `StatusAuthorised` between `StatusPending` and `StatusPaid` in an `iota` block, and statuses were stored as integers, so every stored value after the insertion now names the next constant. Fix: store and send names (`MarshalText`), append new constants at the end if numbers are ever stored, and migrate the data that was written in between.

**Clients show "out of stock" as "unknown" and dates as the year 1.** Symptom: a mobile app treats a product with a missing `qty` as an error and displays `0001-01-01` for orders not yet refunded. Diagnosis: `omitempty` on an `int` dropped the meaningful zero, and `omitempty` on a `time.Time` never omitted anything. Fix: no `omitempty` on fields whose zero is meaningful (or a pointer, if absence must be expressible), `omitzero` on structs, and a golden test of the encoded JSON.

**A counter undercounts under load.** Symptom: totals lower than the event logs, only in production. Diagnosis: a method with a value receiver on a struct holding a mutex; every call locked a copy. `go vet`'s `copylocks` reports it, if `go vet` runs in CI. Fix: pointer receivers, and vet as a required check.

## What a reviewer flags

- **A `string` field holding one of a fixed set of values.** A defined type with constants, parsed where it enters.
- **An `iota` enum whose zero is a real state, or whose numbers reach storage.** Name the zero; marshal names.
- **A `switch` on an enum with no `default`, or a `default` that returns a plausible answer.** Refuse the unexpected value, and name it.
- **`map[string]any` or `any` parameters that are then type-switched.** A struct, a small interface or a type parameter.
- **Two parameters of the same primitive type** (`userID, orderID int64`). Defined types.
- **Exported fields plus a `Validate` method.** Unexported fields and a constructor that is the only check; an `IsZero` for the zero value.
- **`omitempty` on a number, a `bool` or a `time.Time`.** Decide what absence means; `omitzero` for structs.
- **A pointer field and a `bool` that mean the same thing.** One field.
- **An embedded type in an exported struct.** Delegate explicitly.
- **A value receiver on a type with a mutex.** Pointer receivers.
- **`float64` for money, `int` for durations, `==` on `time.Time`.**

## Exercises

```exercise
id: order-status-type
title: "Fix it: a status that accepts typos"
prompt: |
  `Order.Status` is a bare string. `Refundable` misspells "cancelled", so
  cancelled orders are never refundable, and `DecodeOrder` accepts any
  status a client sends, "shiped" included.

  The tests describe the type a reviewer asked for, so the test file does
  not compile until it exists:

  - a `Status` type with the constants `StatusPending`, `StatusPaid`,
    `StatusShipped` and `StatusCancelled`, used as the type of
    `Order.Status`;
  - JSON carries a status as its name (`"shipped"`), and a `Status`
    prints as that name;
  - `DecodeOrder` returns an error that names the bad value for an
    unknown status, and an error for an order with no status at all;
  - encoding an order whose status is not one of the four is an error.

  Integer or string underlying type: your choice. Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import "encoding/json"

    // Order is one order as the orders API sends it.
    type Order struct {
    	ID     int64  `json:"id"`
    	Status string `json:"status"` // "pending", "paid", "shipped" or "cancelled"
    	Total  int64  `json:"total_cents"`
    }

    // DecodeOrder parses one order from the orders API.
    func DecodeOrder(data []byte) (Order, error) {
    	var o Order
    	if err := json.Unmarshal(data, &o); err != nil {
    		return Order{}, err
    	}
    	return o, nil
    }

    // Refundable reports whether the customer can get their money back: the
    // order has been paid, or it has been cancelled.
    func Refundable(o Order) bool {
    	return o.Status == "paid" || o.Status == "canceled"
    }
test_file:
  go: |
    package exercise

    import (
    	"encoding/json"
    	"fmt"
    	"strings"
    	"testing"
    )

    func TestDecodesEveryKnownStatus(t *testing.T) {
    	for name, want := range map[string]Status{
    		"pending":   StatusPending,
    		"paid":      StatusPaid,
    		"shipped":   StatusShipped,
    		"cancelled": StatusCancelled,
    	} {
    		o, err := DecodeOrder([]byte(`{"id": 1, "status": "` + name + `", "total_cents": 500}`))
    		if err != nil || o.Status != want {
    			t.Errorf("DecodeOrder with status %q = %v, %v; want %v, nil", name, o.Status, err, want)
    		}
    	}
    }

    func TestRejectsAnUnknownStatus(t *testing.T) {
    	o, err := DecodeOrder([]byte(`{"id": 1, "status": "shiped", "total_cents": 500}`))
    	if err == nil {
    		t.Fatalf("DecodeOrder with status %q = %+v, nil; want an error", "shiped", o)
    	}
    	if !strings.Contains(err.Error(), "shiped") {
    		t.Errorf("error %q does not name the bad value %q", err, "shiped")
    	}
    }

    func TestRejectsAMissingStatus(t *testing.T) {
    	o, err := DecodeOrder([]byte(`{"id": 1, "total_cents": 500}`))
    	if err == nil {
    		t.Errorf("DecodeOrder without a status = %+v, nil; want an error", o)
    	}
    }

    func TestPaidAndCancelledOrdersAreRefundable(t *testing.T) {
    	for status, want := range map[Status]bool{
    		StatusPending:   false,
    		StatusPaid:      true,
    		StatusShipped:   false,
    		StatusCancelled: true,
    	} {
    		if got := Refundable(Order{ID: 1, Status: status}); got != want {
    			t.Errorf("Refundable(order with status %v) = %v, want %v", status, got, want)
    		}
    	}
    }

    func TestEncodesTheStatusByName(t *testing.T) {
    	b, err := json.Marshal(Order{ID: 7, Status: StatusShipped, Total: 500})
    	want := `{"id":7,"status":"shipped","total_cents":500}`
    	if err != nil || string(b) != want {
    		t.Errorf("json.Marshal = %s, %v; want %s, nil", b, err, want)
    	}
    }

    func TestRefusesToEncodeAnOrderWithoutAStatus(t *testing.T) {
    	b, err := json.Marshal(Order{ID: 7, Total: 500})
    	if err == nil {
    		t.Errorf("json.Marshal of an order with the zero status = %s, nil; want an error", b)
    	}
    }

    func TestAStatusPrintsAsItsName(t *testing.T) {
    	if got := fmt.Sprint(StatusCancelled); got != "cancelled" {
    		t.Errorf("fmt.Sprint(StatusCancelled) = %q, want %q", got, "cancelled")
    	}
    }
hints:
  - "`encoding/json` calls `UnmarshalText` on a `*Status` when it decodes a JSON string, and `MarshalText` on a `Status` when it encodes one. Return an error from either to refuse a value."
  - "For a key that is absent, `UnmarshalText` is never called and the field keeps its zero value. Make the zero value mean \"not set\", and check for it in `DecodeOrder`."
  - "With a `switch` over the four constants in `Refundable`, a `default` that panics with the value turns a forgotten status into a message instead of a wrong answer."
```

```exercise
id: discount-constructor
title: "Make it idiomatic: one constructor, no Validate"
prompt: |
  `Discount` has exported fields and a `Validate` method. `NewDiscount`
  calls it, and so, to be safe, do `Apply` and `String`, because with
  exported fields any package can build or change a `Discount` without
  going through `NewDiscount`. Every test passes.

  Make the constructor the only check: unexported fields, so that outside
  this package a `Discount` can only come from `NewDiscount` (or be the
  zero value), and no `Validate` method or other validation function
  called from the methods. The zero `Discount` is the one value you cannot
  prevent: `Apply` must still refuse it, without re-validating anything
  else.

  The tests are in package `exercise_test`, so like any other package they
  see only exported names. Done when they still pass and the checks are
  quiet: no exported field in `Discount`, nothing named `Validate`, and no
  function or method whose name starts with `validate`, `check`, `verify`,
  `valid` or `isValid`.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"strings"
    	"time"
    )

    // Discount is a promotional code worth a percentage off until it expires.
    type Discount struct {
    	Code    string
    	Percent int
    	Expires time.Time
    }

    // NewDiscount makes a discount. The code is trimmed and upper-cased.
    func NewDiscount(code string, percent int, expires time.Time) (Discount, error) {
    	d := Discount{
    		Code:    strings.ToUpper(strings.TrimSpace(code)),
    		Percent: percent,
    		Expires: expires,
    	}
    	if err := d.Validate(); err != nil {
    		return Discount{}, err
    	}
    	return d, nil
    }

    // Validate reports whether the discount is well formed. Call it before
    // using a discount.
    func (d Discount) Validate() error {
    	if d.Code == "" {
    		return errors.New("discount code is empty")
    	}
    	for _, r := range d.Code {
    		if (r < 'A' || r > 'Z') && (r < '0' || r > '9') {
    			return fmt.Errorf("discount code %q: only letters and digits are allowed", d.Code)
    		}
    	}
    	if d.Percent < 1 || d.Percent > 100 {
    		return fmt.Errorf("discount %s: %d%% is not between 1%% and 100%%", d.Code, d.Percent)
    	}
    	if d.Expires.IsZero() {
    		return fmt.Errorf("discount %s has no expiry date", d.Code)
    	}
    	return nil
    }

    // Apply returns the price in cents after the discount, at time now.
    func (d Discount) Apply(cents int64, now time.Time) (int64, error) {
    	if err := d.Validate(); err != nil {
    		return 0, err
    	}
    	if !now.Before(d.Expires) {
    		return 0, fmt.Errorf("discount %s expired on %s", d.Code, d.Expires.Format(time.DateOnly))
    	}
    	return cents - cents*int64(d.Percent)/100, nil
    }

    // String describes the discount for a receipt.
    func (d Discount) String() string {
    	if err := d.Validate(); err != nil {
    		return "invalid discount"
    	}
    	return fmt.Sprintf("%s (%d%% off until %s)", d.Code, d.Percent, d.Expires.Format(time.DateOnly))
    }
test_file:
  go: |
    package exercise_test

    import (
    	"testing"
    	"time"

    	"exercise"
    )

    // This file is outside package exercise: like any other package, it sees
    // only exported names.

    var (
    	expires = time.Date(2026, time.June, 30, 0, 0, 0, 0, time.UTC)
    	during  = time.Date(2026, time.June, 1, 12, 0, 0, 0, time.UTC)
    )

    func TestNewDiscountNormalisesTheCode(t *testing.T) {
    	d, err := exercise.NewDiscount(" spring25 ", 25, expires)
    	if err != nil {
    		t.Fatalf("NewDiscount(%q, 25, expires) error: %v", " spring25 ", err)
    	}
    	if got, want := d.String(), "SPRING25 (25% off until 2026-06-30)"; got != want {
    		t.Errorf("String() = %q, want %q", got, want)
    	}
    }

    func TestNewDiscountRejectsAPercentOutsideOneToHundred(t *testing.T) {
    	for _, percent := range []int{-5, 0, 101} {
    		if d, err := exercise.NewDiscount("SPRING25", percent, expires); err == nil {
    			t.Errorf("NewDiscount(%q, %d, expires) = %v, nil; want an error", "SPRING25", percent, d)
    		}
    	}
    }

    func TestNewDiscountRejectsABadCode(t *testing.T) {
    	for _, code := range []string{"", "   ", "SPRING-25", "ÉTÉ25"} {
    		if d, err := exercise.NewDiscount(code, 25, expires); err == nil {
    			t.Errorf("NewDiscount(%q, 25, expires) = %v, nil; want an error", code, d)
    		}
    	}
    }

    func TestNewDiscountRejectsAMissingExpiry(t *testing.T) {
    	if d, err := exercise.NewDiscount("SPRING25", 25, time.Time{}); err == nil {
    		t.Errorf("NewDiscount with a zero expiry = %v, nil; want an error", d)
    	}
    }

    func TestApplyTakesThePercentOff(t *testing.T) {
    	d, err := exercise.NewDiscount("SPRING25", 25, expires)
    	if err != nil {
    		t.Fatalf("NewDiscount: %v", err)
    	}
    	got, err := d.Apply(1999, during)
    	if err != nil || got != 1500 {
    		t.Errorf("Apply(1999, during) = %d, %v; want 1500, nil", got, err)
    	}
    }

    func TestApplyRefusesAnExpiredDiscount(t *testing.T) {
    	d, err := exercise.NewDiscount("SPRING25", 25, expires)
    	if err != nil {
    		t.Fatalf("NewDiscount: %v", err)
    	}
    	if got, err := d.Apply(1999, expires); err == nil {
    		t.Errorf("Apply(1999, at expiry) = %d, nil; want an error", got)
    	}
    }

    func TestTheZeroDiscountIsRefused(t *testing.T) {
    	var d exercise.Discount // the one value a constructor cannot prevent
    	if got, err := d.Apply(1999, during); err == nil {
    		t.Errorf("zero Discount: Apply(1999, during) = %d, nil; want an error", got)
    	}
    }
forbid:
  - pattern: 'type\s+Discount\s+struct\s*\{[^}]*\n\s*[A-Z]'
    message: "An exported field lets any package build or change a Discount without NewDiscount. Unexport the fields."
  - pattern: '\bValidate\b'
    message: "No Validate method: NewDiscount is the only check, and a Discount that exists has passed it."
  - pattern: 'func\s*(?:\([^)]*\)\s*)?(?i:validate|check|verify|valid|isvalid)\w*\s*\('
    message: "No separate validation function: check once, in NewDiscount."
hints:
  - "Move the checks from `Validate` into `NewDiscount`, working on the arguments, and build the struct only when they pass."
  - "Lower-case the field names; the tests never touch them, only `NewDiscount`, `Apply` and `String`."
  - "The zero `Discount` has an empty code. An `IsZero` method makes that check readable, and is what `netip.Addr` and `time.Time` offer."
```

## Senior signals

- You give every enumeration a defined type, a named zero that means "not set", and one parser that the JSON, flag and database boundaries all go through.
- You say plainly that Go has no sum types and no exhaustive `switch`, and you compensate on purpose: a `default` that refuses the value, sealed interfaces for variants with data, the `exhaustive` analyzer where the enum is the logic.
- You use defined types for identifiers and units and know their gap: untyped constants and explicit conversions.
- You build domain types with unexported fields and a `ParseX` or `NewX` that is the only check, and design for the zero value with `IsZero`, a useful default, or a pointer.
- You treat struct tags as API: names on every wire field, `omitempty` only where zero means absent, `omitzero` for structs, the encoded form under test.
- You can say what Go enforces by convention, constructors and tests that Rust enforces in the compiler, and where that is enough.

## Check yourself

```quiz
- q: |-
    What does this program print?

    ```go

    const (
    	Free Plan = iota
    	Pro
    	Team
    )

    type Account struct {
    	Name string `json:"name"`
    	Plan Plan   `json:"plan"`
    }

    func main() {
    	var a Account
    	err := json.Unmarshal([]byte(`{"name": "acme", "plan": 7}`), &a)
    	fmt.Println(a.Plan == Free, a.Plan, err)
    }
    ```
  options: ["`false 7 <nil>`", "`true 0 <nil>`", "`false 0` and an error naming the unknown plan", "Nothing: `Plan(7)` is a compile error"]
  answer: 0
  explanation: >-
    An integer enum is an int to encoding/json, so 7 decodes into Plan without complaint: a defined type is not a closed set, and nothing checks it unless Plan has an UnmarshalJSON or UnmarshalText that refuses unknown values. Had the plan key been absent, the field would have kept its zero value and silently become Free, which is why the zero should be a named, invalid value such as PlanUnknown. Nothing here is a compile error: the 7 is decoded at run time.
- q: |-
    Which of the four calls compile?

    ```go fails
    package main

    type UserID int64

    type OrderID int64

    func Cancel(id OrderID) {}

    func main() {
    	var u UserID = 7
    	n := int64(42)
    	Cancel(42)         // A
    	Cancel(OrderID(u)) // B
    	Cancel(n)          // C
    	Cancel(u)          // D
    }
    ```
  options: ["Only A and B", "A, B and C", "Only B", "All four, since every argument is an int64 underneath"]
  answer: 0
  explanation: >-
    The untyped constant 42 converts to OrderID implicitly, and OrderID(u) is an explicit conversion, always allowed between types with the same underlying type. C passes an int64 variable and D a UserID variable, and the compiler rejects both. Defined types stop mistakes made with variables; untyped constants and deliberate conversions pass.
- q: |-
    A client shows "sold out" when it receives a quantity of 0. What should the review ask for?

    ```go
    // Stock is what the inventory API returns for one product. A quantity of 0
    // means sold out, and clients show "sold out" when they see it.
    type Stock struct {
    	SKU      string `json:"sku"`
    	Quantity int    `json:"quantity,omitempty"`
    }
    ```
  options: ["Replace `omitempty` with `omitzero`, which is meant for this case", "Add the `string` option so the zero is sent as `\"0\"`", "Remove `omitempty`, so that a quantity of 0 is always sent", "Make `Quantity` a `*int` so that sold-out products send `null`"]
  answer: 2
  explanation: >-
    With omitempty a quantity of 0 is left out, so the client never sees the 0 it relies on and reads a missing field instead. Removing the option sends 0. omitzero omits zero values too, so it changes nothing for an int; the string option still omits under omitempty; and a pointer would make "sold out" null, which is not what the contract says.
- q: |-
    What does this print on 64-bit Linux?

    ```go
    type A struct {
    	On    bool
    	Count int64
    	Seen  bool
    }

    type B struct {
    	Count int64
    	On    bool
    	Seen  bool
    }

    func main() {
    	fmt.Println(unsafe.Sizeof(A{}), unsafe.Sizeof(B{}))
    }
    ```
  options: ["`10 10`", "`16 16`", "`24 24`", "`24 16`"]
  answer: 3
  explanation: >-
    An int64 must sit at a multiple of 8, so in A the first bool is followed by 7 bytes of padding, and the size is rounded up to a multiple of 8 after the last bool: 1 + 7 + 8 + 1 + 7 = 24. In B the two bools share the 8 bytes after Count: 8 + 1 + 1 + 6 = 16. Go never reorders fields for you; the fieldalignment analyzer suggests it.
- q: |-
    Code in another package needs a Port. Which change makes `NewPort` the only way to get a non-zero one?

    ```go
    // Port is a TCP port number between 1 and 65535.
    type Port struct {
    	Number int
    }

    // NewPort returns the port, or an error if n is out of range.
    func NewPort(n int) (Port, error) {
    	if n < 1 || n > 65535 {
    		return Port{}, fmt.Errorf("port %d out of range", n)
    	}
    	return Port{Number: n}, nil
    }
    ```
  options: ["Rename `Number` to `number`, with a `Number()` method to read it", "Make `NewPort` return a `*Port` instead of a `Port`", "Add a `Validate` method and call it wherever a `Port` is used", "Give `Number` the type `uint16`, which cannot hold an invalid port"]
  answer: 0
  explanation: >-
    With an exported field, any package can write Port{Number: 70000}. An unexported field can only be set inside the package, so outside it a Port is either from NewPort or the zero value, which an IsZero method can report. A pointer return changes nothing while the field is exported, a Validate method relies on every caller remembering it, and uint16 still admits 0.
```
