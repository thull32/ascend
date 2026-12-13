---
slug: composition-over-inheritance
title: "Composition over inheritance: embedding, constructors and options"
description: Why embedding promotes methods but never overrides them, when to embed and when to name a field, what embedding does to your API and your JSON, constructors and validation, config structs against functional options and builders, accessors without Get, and the tension between useful zero values and impossible states.
minutes: 55
difficulty: medium
tags: [go, golang, embedding, composition, constructors, functional-options, api-design, getters, zero-values]
---
A Python service sends deployment notices. The base class knows how to deliver a message; a subclass for Slack changes only how the message looks. It is the template-method pattern, and Python makes it effortless because every `self.format(...)` call is looked up on the object at run time:

```python
class Notifier:
    def __init__(self, deliver):
        self.deliver = deliver

    def format(self, event):
        return f"[{event.kind}] {event.msg}"

    def send(self, event):
        self.deliver(self.format(event))


class SlackNotifier(Notifier):
    def format(self, event):
        return f":rotating_light: *{event.kind.upper()}* {event.msg}"
```

Ported to Go in the first month, the subclass becomes a struct that embeds the base, and the override becomes a method with the same name. It compiles without a warning from `go vet` or staticcheck:

```go
// Notifier formats an event and hands the text to deliver.
type Notifier struct {
	deliver func(string)
}

// Format renders an event as plain text.
func (n *Notifier) Format(e Event) string {
	return fmt.Sprintf("[%s] %s", e.Kind, e.Msg)
}

// Send formats the event and delivers it.
func (n *Notifier) Send(e Event) {
	n.deliver(n.Format(e))
}

// SlackNotifier "overrides" Format, the way a subclass would.
type SlackNotifier struct {
	Notifier
}

// Format renders an event with Slack markup.
func (s *SlackNotifier) Format(e Event) string {
	return fmt.Sprintf(":rotating_light: *%s* %s", strings.ToUpper(e.Kind), e.Msg)
}

func main() {
	s := &SlackNotifier{Notifier{deliver: func(text string) { fmt.Println(text) }}}
	e := Event{"deploy", "api v2.3.1 is live"}
	fmt.Println(s.Format(e)) // the outer Format
	s.Send(e)                // Send calls the inner Format
}
```

```text
:rotating_light: *DEPLOY* api v2.3.1 is live
[deploy] api v2.3.1 is live
```

The unit test that calls `s.Format` passes. The message that reaches Slack is the plain one. The review comment is short: "Embedding isn't inheritance. `Send` will never call your `Format`." This lesson covers what embedding is and when it is the right tool, then the Go habits that replace the class: composition through a small interface, a constructor only when the zero value cannot do the job, and a deliberate choice among config structs, functional options and builders where Python has keyword arguments. It assumes the interfaces section of [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials), [zero values](/learn/go/the-go-way/zero-values-and-composite-types) and [receivers and method sets](/learn/go/the-go-way/methods-and-interfaces).

## Embedding promotes; it does not override

An embedded field is a field whose name is its type's name. `SlackNotifier{Notifier}` has one field, called `Notifier`. What embedding adds is a rule about selectors. The Go specification's section on selectors says that for a value `x` of struct type, `x.f` denotes the field or method at the *shallowest depth* where there is such an `f`, and that a selector is illegal if there is not exactly one `f` at that depth. `Format` declared on `SlackNotifier` is at depth 0; the one on the embedded `Notifier` is at depth 1. `Send` exists only at depth 1, so the spec's section on struct types calls it *promoted*: `s.Send(e)` is legal, and the compiler rewrites it to `s.Notifier.Send(e)`.

Trace the call:

| Step | Expression | What the compiler resolved |
|---|---|---|
| 1 | `s.Send(e)` | No `Send` at depth 0; one at depth 1, in the field `Notifier` |
| 2 | becomes `(&s.Notifier).Send(e)` | The receiver is the inner `*Notifier`, not `s` |
| 3 | inside `Send`: `n.Format(e)` | `n` has static type `*Notifier`, which has `Format` at depth 0 |
| 4 | calls `(*Notifier).Format` | Fixed at compile time; nothing records that `n` lives inside a `SlackNotifier` |

Step 2 is the sentence Effective Go's "Embedding" section puts first: when an embedded type's method is invoked, "the receiver of the method is the inner type, not the outer one." Step 4 is the Go FAQ's answer to "How do I get dynamic dispatch of methods?": the only way is through an interface; methods on a concrete type are always resolved statically. Python's `self` is the whole object, so `self.format` finds the subclass. Go's `n` is only the embedded part, and the embedded part has no idea it is embedded.

The second Python intuition that fails is "is-a". A `SlackNotifier` is not a `Notifier`; it *contains* one:

```go fails
func main() {
	s := &SlackNotifier{}
	audit(s)
	var n Notifier = *s
	_ = n
}
```

```text
./not_is_a.fails.go:12:8: cannot use s (variable of type *SlackNotifier) as *Notifier value in argument to audit
./not_is_a.fails.go:13:19: cannot use *s (variable of struct type SlackNotifier) as Notifier value in variable declaration
```

You can pass `&s.Notifier` explicitly, and then the function gets the inner value and nothing else. The only polymorphism in Go is interface satisfaction: because promoted methods join the outer type's method set (the spec's struct-types rules; the [methods and interfaces lesson](/learn/go/the-go-way/methods-and-interfaces) covers method sets), `*SlackNotifier` satisfies any interface `*Notifier` satisfies. That is the mechanism the idiom uses.

## The idiom: hold the part that varies

The Python design had one fixed algorithm (`send`) and one varying step (`format`). Go expresses that directly: the varying step becomes a small interface, and the fixed algorithm holds a value of it.

```go
// A Formatter renders an event for one destination.
type Formatter interface {
	Format(Event) string
}

// Notifier sends events, rendered by the Formatter it was given.
type Notifier struct {
	format  Formatter
	deliver func(string)
}

func NewNotifier(f Formatter, deliver func(string)) *Notifier {
	return &Notifier{format: f, deliver: deliver}
}

// Send formats the event and delivers it.
func (n *Notifier) Send(e Event) {
	n.deliver(n.format.Format(e))
}
```

`n.format.Format(e)` is a call through an interface, so it dispatches on whatever the field holds at run time: the dynamic dispatch Python gave you implicitly, now in one visible place. Each formatter is its own small type, and a one-off formatter does not need a type at all:

```go
// FormatterFunc lets an ordinary function be a Formatter.
type FormatterFunc func(Event) string

func (f FormatterFunc) Format(e Event) string { return f(e) }

func main() {
	stdout := func(text string) { fmt.Println(text) }
	e := Event{"deploy", "api v2.3.1 is live"}
	NewNotifier(PlainText{}, stdout).Send(e)
	NewNotifier(Slack{}, stdout).Send(e)
	NewNotifier(FormatterFunc(func(e Event) string { return e.Msg }), stdout).Send(e)
}
```

```text
[deploy] api v2.3.1 is live
:rotating_light: *DEPLOY* api v2.3.1 is live
api v2.3.1 is live
```

The dependency is now explicit: a reader of `Notifier` sees that formatting is pluggable and what the contract is, tests can pass a fake `Formatter`, and formatters compose (one can wrap another) where a hierarchy allows one axis of variation. This is the Go FAQ's argument for having no type inheritance: types relate through the interfaces they satisfy, declared by the code that uses them, so there is no hierarchy to design up front.

`FormatterFunc` is the standard library's most copied trick. `net/http` declares `type HandlerFunc func(ResponseWriter, *Request)` and gives it one method, `ServeHTTP`, which calls the function. Methods can be declared on any named type you define, not only structs: a function type, a slice, a map, a float.

```go
// Celsius is a float64 with a unit and a way to print itself.
type Celsius float64

func (c Celsius) String() string { return fmt.Sprintf("%.1f°C", float64(c)) }

// Tags is a slice type with the one query its callers need.
type Tags []string

func (t Tags) Has(tag string) bool {
	for _, x := range t {
		if strings.EqualFold(x, tag) {
			return true
		}
	}
	return false
}

func health(w http.ResponseWriter, r *http.Request) {
	fmt.Fprintln(w, "ok")
}

func main() {
	fmt.Println(Celsius(21.456), Tags{"prod", "EU"}.Has("eu"))

	var h http.Handler = http.HandlerFunc(health) // a conversion, not a call
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest("GET", "/healthz", nil))
	fmt.Print(rec.Body.String())
}
```

```text
21.5°C true
ok
```

`time.Duration` (an `int64`), `http.Header` (a map) and `sort.IntSlice` (a slice) are the same idea in the standard library. Where Python writes a class to attach a method to a value, Go names the type; the value stays a plain number, map or function.

## When embedding is the right tool

Embedding is delegation without the boilerplate, and three uses of it are idiomatic.

**Exposing the whole method set of another implementation.** `bufio.ReadWriter` is `struct { *Reader; *Writer }`. Effective Go uses it as the example: without embedding you would write forwarding methods for `Read`, `ReadString`, `Write`, `Flush` and the rest, and "by embedding the structs directly, we avoid this bookkeeping." It also shows the rule's edge. Measured with reflection on Go 1.27.1, `*bufio.Reader` has 15 methods and `*bufio.Writer` 11, but `*bufio.ReadWriter` has 20: `Reset`, `Size` and `Buffered` exist on both at depth 1, so none of the three is promoted, and `rw.Buffered()` does not compile. Embedding two types gives you the union of their methods minus every name they share.

**Composing interfaces.** `io.ReadWriter` is `interface { Reader; Writer }`, and `io.ReadCloser`, `io.ReadWriteSeeker` and their siblings are built the same way. This is the uncontroversial use: an interface embedding another adds its methods to the contract, and there is no receiver to get wrong.

**Wrapping an interface value to change one method.** Middleware that records a handler's status code embeds the `http.ResponseWriter` it wraps and overrides only `WriteHeader`:

```go
// statusRecorder remembers the status code a handler wrote. Embedding the
// interface promotes Header, Write and WriteHeader; it overrides one of them.
type statusRecorder struct {
	http.ResponseWriter
	status int
}

func (r *statusRecorder) WriteHeader(code int) {
	r.status = code
	r.ResponseWriter.WriteHeader(code)
}
```

This works because the *caller* of `WriteHeader` is the handler, which holds the wrapper. It is the opposite situation from the notifier, where the caller of `Format` was the inner type itself. The rule of thumb: embedding lets *outsiders* see your override; it never lets the embedded value see it. The wrapper has a trap of its own, covered under production failures below.

**The `sync.Mutex` argument.** Embedding a mutex makes `c.Lock()` read nicely, and it promotes `Lock`, `Unlock` and `TryLock` into the method set of your type. On an exported type that means every caller can take your lock, and it is now part of your API forever. Uber's style guide (one company's conventions) says do not embed a mutex "even if the struct is not exported"; its section "Zero-value Mutexes are Valid" shows a named `mu sync.Mutex` as the good form. Go's own source is less strict. In Go 1.27.1, outside tests and vendored code, about 150 struct fields name a mutex and 24 embed one, and every one of the 24 is in an unexported type or an anonymous package-level variable such as `var hosts struct { sync.Mutex; ... }` in `net`. That is the boundary this course uses: name the mutex in anything exported; embedding it in a private helper struct is harmless, and naming it there costs two characters. (Copying a struct that contains a mutex is a separate bug, covered in the lesson on sharing memory safely.)

## What embedding does to your API and your JSON

An embedded exported type is an exported field. Every promoted method and field is part of your type's API, which has four consequences that a named field avoids:

1. **You cannot take it back.** Removing the embedded type, or replacing it with another that has the same methods, breaks every caller that used a promoted name. Uber's "Avoid Embedding Types in Public Structs" lists these, plus the one that surprises people: adding a method to an embedded *interface* is a breaking change for every caller who fills that field with an implementation of their own.
2. **Your API grows when theirs does.** A new method in the embedded type is promoted into yours with the next dependency upgrade, without a line of your code changing.
3. **It can shrink silently too.** If the new method's name collides at the same depth with another embedded type's (the `bufio` case), both disappear from your method set. Code that assigned your type to an interface needing that method stops compiling; a type assertion that looked for it fails at run time instead.
4. **Documentation hides it.** `go doc bufio.ReadWriter` prints the struct, its constructor and no methods at all; a reader has to know to look up two other types to learn what it can do.

`encoding/json` treats embedding as flattening, which is usually what you want and occasionally a disaster:

```go
// Deploy embeds time.Time to get Before, After and Format "for free".
type Deploy struct {
	time.Time
	Service string `json:"service"`
	Version string `json:"version"`
}

type Customer struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

type Shipment struct {
	ID      string `json:"id"`
	Carrier string `json:"carrier"`
}

// Order embeds two types that both have an ID field.
type Order struct {
	Customer
	Shipment
}

func main() {
	at := time.Date(2026, 12, 13, 9, 30, 0, 0, time.UTC)
	b, _ := json.Marshal(Deploy{Time: at, Service: "api", Version: "v2.3.1"})
	fmt.Println(string(b))

	b, _ = json.Marshal(Order{Customer{"c-17", "Ada"}, Shipment{"s-204", "DHL"}})
	fmt.Println(string(b))
}
```

```text
"2026-12-13T09:30:00Z"
{"name":"Ada","carrier":"DHL"}
```

The first line is the whole `Deploy`: embedding promoted `time.Time`'s `MarshalJSON`, so `Deploy` is now a `json.Marshaler` that encodes as a bare timestamp. The second line lost both IDs: the `encoding/json` documentation says that when several fields share a name at the least nested level and none is tagged to break the tie, "all are ignored; no error occurs." In Go code the same collision is at least a compile error, as soon as you use it:

```go fails
func main() {
	o := Order{Customer{"c-17", "Ada"}, Shipment{"s-204", "DHL"}}
	fmt.Println(o.Name, o.Carrier)
	fmt.Println(o.ID)
}
```

```text
./ambiguous.fails.go:17:16: ambiguous selector o.ID
```

The fix for both is a named field (``At time.Time `json:"at"` ``) or, for intended nesting, a JSON tag on the embedded field, which the package documents as making it a named object rather than flattened.

## Constructors: when you need one, and what it returns

Python always runs `__init__`. Go runs nothing: a `var b bytes.Buffer` or a `Notifier{}` literal exists with every field at its zero value. So a Go constructor is optional, and the first design question is whether the zero value can be made to work. The [zero values lesson](/learn/go/the-go-way/zero-values-and-composite-types) covers that side; here is the other.

Write a `NewX` function when the zero value cannot work: a map that must be allocated, a required dependency, an invariant between fields. The conventions, all visible in the standard library:

- **Name.** `NewX` returns an `X`. When a package exists to provide one type, the constructor is just `New`: `list.New`, `ring.New`, and the `widget.NewWidget -> widget.New` example in Google's style decisions, "Repetition". The [packages and naming lesson](/learn/go/the-go-way/packages-and-naming) covers why.
- **Pointer or value.** Return a pointer for a type with identity, mutable state or a lock (`bufio.NewReader`, `bytes.NewBuffer`); return a value for a small immutable value type (`time.Date`, `netip.AddrFrom4`). Return the concrete type, not an interface ("accept interfaces, return structs").
- **An error when construction can fail.** `url.Parse` and `regexp.Compile` return `(T, error)`. A `MustX` variant that panics (`regexp.MustCompile`) exists only for inputs fixed at compile time, such as a package-level pattern.

The constructor is also where validation belongs, so that the rest of the code can assume the invariant instead of re-checking it. Unexported fields stop other packages from breaking it afterwards:

```go
// Backoff computes exponentially growing delays between retries.
// Create one with NewBackoff.
type Backoff struct {
	base, max time.Duration // invariant: 0 < base <= max
}

// NewBackoff returns a Backoff whose delays start at base and stop growing at max.
func NewBackoff(base, max time.Duration) (*Backoff, error) {
	if base <= 0 || max < base {
		return nil, fmt.Errorf("backoff: need 0 < base <= max, got base=%v max=%v", base, max)
	}
	return &Backoff{base: base, max: max}, nil
}
```

Unexported fields protect the invariant against assignment. They do not protect it against the zero value, because any package can still write `var b retry.Backoff`:

```go
	var zero Backoff // nothing stops a caller from skipping NewBackoff
	fmt.Println(zero.Next(0), zero.Next(3))
```

```text
0s 0s
```

A retry loop driven by that value retries with no delay at all: a client that was meant to back off hammers the server instead. This is the real tension in Go type design, and the lesson returns to it at the end. Constructors that validate, and types whose fields are all unexported, are developed further in the errors-and-types module's lesson on designing types.

## Many optional settings: three shapes

Python solves optional configuration in the signature: `def __init__(self, endpoint, *, timeout=5.0, retries=3, logger=None)`. Callers name what they change and skip the rest. Go has no keyword arguments, no default values and no overloading (the FAQ's entry on overloading explains that matching methods by name only was a deliberate simplification). So a constructor for a webhook sender with one required argument and three optional ones can take one of three shapes.

**A config struct.** The standard library's way: `http.Server`, `tls.Config`, `net.Dialer` and `slog.HandlerOptions` are structs whose zero fields mean "use the default".

```go
// Config configures a Sender. The zero value of every field selects its default.
type Config struct {
	// Timeout bounds each delivery attempt. Zero means 5s.
	Timeout time.Duration
	// Retries is how many times a failed delivery is retried.
	// Zero means 3; a negative value means never retry.
	Retries int
	// Logger receives a line for each failed attempt. Nil means slog.Default().
	Logger *slog.Logger
}
```

The weakness is visible in the `Retries` comment. When zero means "default", a caller cannot ask for zero. The standard library's answer is a negative sentinel: `net.Dialer.KeepAlive` documents that zero selects a default of 15 seconds and a negative value disables keep-alives. It works, and it reads badly at the call site (`Retries: -1`).

**Functional options.** Rob Pike described the pattern in "Self-referential functions and the design of options" (2014), after, in his words, trying "most of the obvious ways: option structs, lots of methods, variant constructors"; Dave Cheney's talk ["Functional options for friendly APIs"](https://dave.cheney.net/2014/10/17/functional-options-for-friendly-apis) (2014) made it popular. Each option is a function that modifies the value under construction:

```go
// An Option configures a Sender.
type Option func(*Sender) error

// WithTimeout bounds each delivery attempt. Default: 5s.
func WithTimeout(d time.Duration) Option {
	return func(s *Sender) error {
		if d <= 0 {
			return fmt.Errorf("webhook: timeout %v is not positive", d)
		}
		s.timeout = d
		return nil
	}
}

// WithRetries sets how many times a failed delivery is retried; 0 disables
// retrying. Default: 3.
func WithRetries(n int) Option {
	return func(s *Sender) error {
		if n < 0 {
			return fmt.Errorf("webhook: negative retries %d", n)
		}
		s.retries = n
		return nil
	}
}
```

```go
	s := &Sender{endpoint: u, timeout: 5 * time.Second, retries: 3, logger: slog.Default()}
	for _, opt := range opts {
		if err := opt(s); err != nil {
			return nil, err
		}
	}
	return s, nil
```

Defaults live in one line, "zero retries" is expressible, each option validates its own input and carries its own doc comment, and `New(endpoint)` with no options is the common call. Cheney's slide of what the pattern buys lists sensible defaults, high configurability, room to grow over time, self-documentation, safety for newcomers, and never needing `nil` or an empty value "to keep the compiler happy". Pike's original went further: each option returns its own inverse, so a caller can `defer` restoring a setting. Almost nobody copies that part.

**A builder.** `NewBuilder(endpoint).Timeout(2*time.Second).Retries(0).Build()`. Common in Java, rare in Go, for reasons that show in the code. A chained method cannot return an error, so each setter has to stash the first one for `Build` to report:

```go
func (b *Builder) Timeout(d time.Duration) *Builder {
	if d <= 0 && b.err == nil {
		b.err = fmt.Errorf("webhook: timeout %v is not positive", d)
	}
	b.s.timeout = d
	return b
}
```

The builder also duplicates every field of the thing it builds, and a Go composite literal with field names already gives the readability a builder exists to provide. (Rust, which has no such literal with defaults, settled the other way; the Rust track's lesson on the API guidelines covers its builders.)

Here are the three call sites side by side, as another package would write them:

```go fragment
s, err := webhook.New(url, webhook.Config{Timeout: 2 * time.Second, Retries: -1})
s, err := webhook.New(url, webhook.WithTimeout(2*time.Second), webhook.WithRetries(0))
s, err := webhook.NewBuilder(url).Timeout(2 * time.Second).Retries(0).Build()
```

| | Config struct | Functional options | Builder |
|---|---|---|---|
| Discoverability | Every setting is a field in one doc block | Options are scattered functions; grouped in docs only because they return `Option` | Methods on the builder, in one place |
| Defaults | Zero means default; explicit zero needs a sentinel | Set once in the constructor; any value is expressible | Set in `NewBuilder`; any value is expressible |
| Validation | All at once in `New`, with every field in view | Per option, plus cross-field checks after the loop | Deferred: errors are stored and reported by `Build` |
| Extensibility | Add a field; zero must keep meaning the old behaviour | Add a function; third parties can add options if the type allows | Add a method |
| Call site | Field names, one literal; `Retries: -1` reads badly | Reads as prose; long imports of `webhook.With…` | Fluent, but a chain hides where an error came from |
| Code to write | One struct, one function | A type plus a function per option | A type plus a method per setting and `Build` |

Cost does not decide it. Measured with `testing.Benchmark` on Go 1.27.1 (a 32-thread Ryzen 9 9950X3D under WSL2), each shape made 2 allocations per call, the same 2 that `url.Parse` and the `Sender` itself need, because the option closures and the builder were inlined and stayed on the stack. With inlining disabled (`-gcflags=-l`) options took 5 and the builder 3. Times were a few hundred nanoseconds for all four variants, including `url.Parse` alone, with run-to-run noise larger than the differences. A constructor runs once per client; pick by what the call site and the docs look like.

## Getters, setters and exported fields

Python lets you start with a plain attribute and turn it into a `@property` later without changing a caller. Go cannot: `c.Timeout` and `c.Timeout()` are different syntax, so switching from a field to a method breaks every caller. The Go answer is to decide once, by asking whether there is an invariant.

**No invariant: export the field.** Any pair of floats is a point. `http.Server.Addr`, every field of `url.URL` and of `tls.Config` are exported, because there is nothing for a method to protect. Wrapping them in `GetAddr`/`SetAddr` adds two functions and no safety. (Exported configuration fields do come with a rule about time instead: `tls.Config` documents that after one has been passed to a TLS function it must not be modified.)

**An invariant, a derived value or a lock: unexported field, accessor methods.**

```go
// Account has an owner that must never be empty, and every change of owner
// is recorded. The field is unexported so that SetOwner is the only way in.
type Account struct {
	owner   string
	history []string
}

// Owner returns the account's current owner.
func (a *Account) Owner() string { return a.owner }

// SetOwner transfers the account and records the previous owner.
func (a *Account) SetOwner(name string) error {
	if name == "" {
		return errors.New("account: owner must not be empty")
	}
	a.history = append(a.history, a.owner)
	a.owner = name
	return nil
}
```

The naming rule is Effective Go's "Getters": for a field `owner`, the getter is `Owner`, not `GetOwner`, and the setter, if there is one, is `SetOwner`; there is "nothing wrong with providing getters and setters yourself", but it is "neither idiomatic nor necessary to put `Get` into the getter's name." Google's style decisions, "Getters", make it a rule and add a refinement: if the method does real work, such as a computation or a remote call, use a verb like `Compute` or `Fetch` so the reader expects it to take time or fail. `Get` stays for things that really are a GET, such as `http.Get`.

## Useful zero values against impossible states

Two good rules pull against each other in Go type design. Effective Go's section on allocation with `new` asks you to make the zero value useful: `bytes.Buffer` and `sync.Mutex` work with no constructor, and a struct made of such fields works too, so `var v SyncedBuffer` is ready. The other rule, familiar from typed functional languages and from the Rust track, says make invalid states unrepresentable. Go cannot fully do the second, because every type has a zero value that any package can create. The `Backoff` above shows what happens when you pretend otherwise.

Go code resolves the tension in one of three ways, in this order of preference:

1. **Make zero mean the default.** If there is a sensible default, let methods substitute it, and the constructor becomes optional:

    ```go
    // Backoff computes exponentially growing delays between retries.
    // The zero value is ready to use: delays start at DefaultBase and stop
    // growing at DefaultMax. Set Base or Max to change them.
    type Backoff struct {
    	Base time.Duration // zero means DefaultBase
    	Max  time.Duration // zero means DefaultMax
    }
    ```

    ```text
    100ms 800ms 30s
    10ms 80ms 1s
    ```

    The first line is `Backoff{}`, the second `Backoff{Base: 10 * time.Millisecond, Max: time.Second}`. `http.Client` works this way: its zero value uses `DefaultTransport`.

2. **Make zero a named, checkable invalid state.** When no default makes sense, document the zero value as invalid and give the type a way to say so. `netip.Addr` documents that "the zero Addr is not a valid IP address" and has `IsValid`; its methods handle the zero value without panicking. Parse at the boundary, and the zero value inside your code means "absent", like `None`.

3. **Constructor plus documentation.** When neither works (a pool that needs a dialer, a client that needs credentials), keep `NewX`, unexported fields and a doc comment that says "create one with `NewX`", and make the zero value fail loudly and early (a method that returns an error, or a nil-pointer panic on first use) rather than quietly doing the wrong thing, as the zero `Backoff` did.

Note that option 1 can bite back: `http.Server`'s zero timeouts mean no timeout at all, a default that is convenient for a demo and dangerous in production. A zero value is useful only if its behaviour is safe.

## What the community settled on, and where it still argues

**Embedding.** The documents agree on the mechanism and differ on the default. Effective Go presents embedding as a convenience and never tells you to avoid it; of its `Job` example with an embedded `*log.Logger` it says "We could have given the `Logger` a field name, of course, but it's not necessary to do so." Google's style guide (guide, decisions and best practices) does not discuss struct embedding at all. Uber's guide is the strict one: "Avoid Embedding Types in Public Structs" says an embedded type "is rarely necessary", and "Embedding in Structs" gives a litmus test, whether you would add *all* of the inner type's exported methods and fields to the outer type directly; if the answer is "some" or "no", use a named field. This course adopts the litmus test, because it follows from the mechanism: embedding is a promise about your method set, so make it only when you mean all of it. In practice that means interfaces in interfaces, wrappers of an interface value, and the rare `bufio.ReadWriter`-style aggregate. Everything else gets a named field.

**Options.** Here the two big style guides really do differ. Uber's guide recommends functional options for constructors and public APIs "that you foresee needing to expand, especially if you already have three or more arguments", and prefers an `Option` interface with an unexported `apply` method over plain closures, so options can be compared in tests and print themselves. Google's best practices, "Function argument lists", present an option struct first, say it is often preferred when callers specify many options or options are shared between functions, call variadic options "the more advanced" technique that "requires a substantial amount of additional code", and say the primary consideration is how the call looks across all expected uses.

This course's position: **a config struct by default, functional options when they earn their code.** The struct matches the standard library, documents every setting in one place, and costs one type. Options earn their complexity when most callers pass none, when there are many rarely used settings, when an option needs validation or several arguments, when an explicit zero must be expressible, or when other packages need to add options (gRPC-Go's `DialOption` is the canonical case). For an internal constructor with three callers they are ceremony: four `With…` functions to save writing one struct literal. And whichever you choose, the required arguments stay positional: options are for what is optional.

## When to break the rule

- **Embed when you mean the whole method set.** A test fake that embeds the interface it fakes is acceptable in a test file, provided you accept the nil-panic risk described below. A wrapper type that exists to decorate one method of an interface should embed it.
- **Positional parameters are fine up to about three, and always fine for required ones.** `strings.Replace(s, old, new, n)` does not need a config struct.
- **Exported fields are wrong when the type is shared across goroutines.** A field anyone can assign cannot be guarded by your mutex; use methods even without an invariant.

## How it fails in production

**An API response turns into a bare timestamp.** Symptom: after a refactor that "reused" `time.Time` (or any type with `MarshalJSON`, such as a `decimal` or a protobuf timestamp) by embedding it, a JSON endpoint returns `"2026-12-13T09:30:00Z"` instead of an object, and clients fail to parse it. Diagnosis: the embedded type's `MarshalJSON` was promoted, so the outer type is now a `json.Marshaler`. Fix: a named field with a tag. A golden-file test of the JSON would have caught it.

**Streaming stops streaming behind middleware.** Symptom: server-sent events or a long poll arrive all at once when the handler returns, but only in production, behind the logging middleware. Diagnosis: the middleware's wrapper embeds `http.ResponseWriter`, so its method set has `Header`, `Write` and `WriteHeader`, and nothing else. The handler's `w.(http.Flusher)` assertion fails and it skips flushing:

```text
original is a Flusher: true
wrapped is a Flusher:  false
Flush via controller:  feature not supported
with Unwrap:           <nil>
```

Fix: give the wrapper an `Unwrap() http.ResponseWriter` method and have handlers flush with `http.NewResponseController(w).Flush()` (Go 1.20 and later), which follows `Unwrap` to the original writer, as the last line shows. Embedding promotes only the methods of the *static* type you embed, never the extra methods of the dynamic value inside it.

**A test fake panics on a method nobody implemented.** Symptom: `panic: runtime error: invalid memory address or nil pointer dereference` in a test, pointing at a call to `Put` or `Delete` on a fake store. Diagnosis: the fake embedded the `Store` interface to satisfy it while implementing only `Get`; the embedded interface value is nil, so every method the fake does not override dereferences nil. The same thing happens in production when a "partial implementation" ships. Fix: implement every method the code under test can reach, or embed a real, working implementation instead of a nil interface.

**A retry storm from a struct literal.** Symptom: after an incident, a downstream sees thousands of requests a second from one client that was supposed to back off exponentially. Diagnosis: a caller wrote `retry.Backoff{}` instead of `retry.NewBackoff(...)`, and the zero value computes zero delays. Fix: make the zero value safe (a default, as above), or make it fail loudly; and in review, treat "you must call the constructor" as a promise the type system does not keep.

## What a reviewer flags

- **A method on an embedding type with the same name as one on the embedded type, written as an override.** Ask who calls it. If the embedded type's own methods call it, the "override" is dead. Fix: an interface field for the varying step.
- **A function that takes the embedded type and is handed the outer one.** It does not compile; the workaround `f(&outer.Inner)` silently drops the outer behaviour. Fix: accept an interface.
- **An embedded type in an exported struct.** Ask whether every promoted method belongs in your API forever. Fix: a named field and the forwarding methods you actually want.
- **An embedded `sync.Mutex` in an exported type.** Fix: `mu sync.Mutex`.
- **An embedded type with `MarshalJSON`, `String` or `Error`.** These change how the outer type prints, encodes or behaves as an `error`. Fix: a named field.
- **A wrapper of `http.ResponseWriter` (or any interface) without `Unwrap`.** Fix: add `Unwrap`, and use `http.ResponseController` for optional methods.
- **`GetX` accessors, or `GetX`/`SetX` pairs around a field with no invariant.** Fix: export the field, or rename to `X`/`SetX`.
- **A constructor with four or more positional parameters, especially adjacent ones of the same type.** Fix: a config struct, or options if the API is public and growing.
- **Functional options on an internal constructor with two callers.** Fix: a config struct.
- **A type whose zero value silently misbehaves.** Fix: make zero mean a safe default, or document and detect it.

## Exercises

```exercise
id: rules-not-overrides
title: "Fix it: the override that is never called"
prompt: |
  The payments importer was ported from a Python class hierarchy. `Importer`
  has an `Import` method that calls `Validate` on every payment, and two
  "subclasses" embed `Importer` and override `Validate`: one rejects refunds,
  the other rejects payments over a limit. Neither override is ever called,
  so both variants accept everything.

  Restructure it as composition: one importer type whose `Import` applies
  the rule (or rules) it holds, where a rule is a small interface that the
  no-refunds and limit checks implement. Keep the constructors' names and
  arguments; they may return the same type. The tests show the behaviour
  each one must keep.

  Done when the tests pass and the checks are quiet. This exercise forbids
  embedding `Importer` in another struct, and more than one `Import` method:
  a copy of `Import` per variant is the override written by hand.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    )

    // Payment is one row of a payments file.
    type Payment struct {
    	ID          string
    	AmountCents int64
    }

    // Importer loads payments into a ledger and keeps the ones Validate accepts.
    // Variants embed it and override Validate.
    type Importer struct {
    	Accepted []Payment
    	Rejected map[string]error // payment ID -> why it was rejected
    }

    // NewImporter returns an Importer that accepts every payment with an ID.
    func NewImporter() *Importer {
    	return &Importer{Rejected: make(map[string]error)}
    }

    // Validate accepts every payment that has an ID. Variants override it.
    func (im *Importer) Validate(p Payment) error {
    	if p.ID == "" {
    		return errors.New("missing ID")
    	}
    	return nil
    }

    // Import validates each payment, keeps the valid ones and records why the
    // others were rejected. It returns how many it accepted.
    func (im *Importer) Import(payments []Payment) int {
    	n := 0
    	for _, p := range payments {
    		if err := im.Validate(p); err != nil {
    			im.Rejected[p.ID] = err
    			continue
    		}
    		im.Accepted = append(im.Accepted, p)
    		n++
    	}
    	return n
    }

    // NoRefundsImporter also rejects refunds (negative amounts), which go
    // through a different system.
    type NoRefundsImporter struct {
    	Importer
    }

    // NewNoRefundsImporter returns an Importer that rejects refunds.
    func NewNoRefundsImporter() *NoRefundsImporter {
    	return &NoRefundsImporter{Importer: *NewImporter()}
    }

    // Validate overrides Importer.Validate.
    func (im *NoRefundsImporter) Validate(p Payment) error {
    	if err := im.Importer.Validate(p); err != nil {
    		return err
    	}
    	if p.AmountCents < 0 {
    		return fmt.Errorf("refund of %d cents", -p.AmountCents)
    	}
    	return nil
    }

    // CappedImporter also rejects payments above a limit, which need a manual
    // review.
    type CappedImporter struct {
    	Importer
    	limitCents int64
    }

    // NewCappedImporter returns an Importer that rejects payments above limitCents.
    func NewCappedImporter(limitCents int64) *CappedImporter {
    	return &CappedImporter{Importer: *NewImporter(), limitCents: limitCents}
    }

    // Validate overrides Importer.Validate.
    func (im *CappedImporter) Validate(p Payment) error {
    	if err := im.Importer.Validate(p); err != nil {
    		return err
    	}
    	if p.AmountCents > im.limitCents {
    		return fmt.Errorf("%d cents is over the %d cent limit", p.AmountCents, im.limitCents)
    	}
    	return nil
    }
test_file:
  go: |
    package exercise

    import (
    	"strings"
    	"testing"
    )

    var batch = []Payment{
    	{ID: "p1", AmountCents: 1500},
    	{ID: "p2", AmountCents: -700}, // a refund
    	{ID: "p3", AmountCents: 250_000},
    	{ID: "", AmountCents: 100}, // no ID
    }

    // ids lists the IDs of the accepted payments, in order.
    func ids(ps []Payment) string {
    	var out []string
    	for _, p := range ps {
    		out = append(out, p.ID)
    	}
    	return strings.Join(out, ",")
    }

    func TestImporterAcceptsEveryPaymentWithAnID(t *testing.T) {
    	im := NewImporter()
    	if n := im.Import(batch); n != 3 {
    		t.Errorf("Import returned %d, want 3", n)
    	}
    	if got := ids(im.Accepted); got != "p1,p2,p3" {
    		t.Errorf("accepted %q, want %q", got, "p1,p2,p3")
    	}
    }

    func TestImporterRejectsAPaymentWithoutAnID(t *testing.T) {
    	im := NewImporter()
    	im.Import(batch)
    	if err, ok := im.Rejected[""]; !ok || err == nil {
    		t.Errorf("Rejected[\"\"] = %v, %v; want an error for the payment with no ID", err, ok)
    	}
    }

    func TestNoRefundsImporterRejectsRefunds(t *testing.T) {
    	im := NewNoRefundsImporter()
    	if n := im.Import(batch); n != 2 {
    		t.Errorf("Import returned %d, want 2 (p2 is a refund)", n)
    	}
    	if got := ids(im.Accepted); got != "p1,p3" {
    		t.Errorf("accepted %q, want %q", got, "p1,p3")
    	}
    	if err := im.Rejected["p2"]; err == nil || !strings.Contains(err.Error(), "refund") {
    		t.Errorf("Rejected[\"p2\"] = %v, want an error that mentions the refund", err)
    	}
    }

    func TestNoRefundsImporterStillRequiresAnID(t *testing.T) {
    	im := NewNoRefundsImporter()
    	im.Import(batch)
    	if err := im.Rejected[""]; err == nil {
    		t.Error("the payment with no ID was not rejected; want the base rule to still apply")
    	}
    }

    func TestCappedImporterRejectsPaymentsOverTheLimit(t *testing.T) {
    	im := NewCappedImporter(100_000)
    	if n := im.Import(batch); n != 2 {
    		t.Errorf("Import returned %d, want 2 (p3 is over the limit)", n)
    	}
    	if got := ids(im.Accepted); got != "p1,p2" {
    		t.Errorf("accepted %q, want %q", got, "p1,p2")
    	}
    	if err := im.Rejected["p3"]; err == nil || !strings.Contains(err.Error(), "limit") {
    		t.Errorf("Rejected[\"p3\"] = %v, want an error that mentions the limit", err)
    	}
    }

    func TestCappedImporterAcceptsAPaymentAtTheLimit(t *testing.T) {
    	im := NewCappedImporter(1500)
    	im.Import([]Payment{{ID: "p1", AmountCents: 1500}})
    	if got := ids(im.Accepted); got != "p1" {
    		t.Errorf("accepted %q, want %q (the limit itself is allowed)", got, "p1")
    	}
    }

    func TestEachImporterKeepsItsOwnResults(t *testing.T) {
    	a, b := NewNoRefundsImporter(), NewNoRefundsImporter()
    	a.Import(batch[:1])
    	if got := ids(b.Accepted); got != "" {
    		t.Errorf("a second importer has accepted %q, want nothing", got)
    	}
    }
forbid:
  - pattern: '(?m)^\s*\*?Importer\s*$'
    message: "Embedding Importer is the shape to replace: its Import can only ever call Importer's own Validate. Give the importer the rule it applies as a field instead."
  - pattern: '(?s)func\s*\([^)]*\)\s*Import\s*\(.*func\s*\([^)]*\)\s*Import\s*\('
    message: "Keep one Import. The variants differ in their rule, not in their algorithm: a copy of Import per variant is the override that embedding cannot give you, written by hand."
hints:
  - "Trace `im.Import(batch)` on a `*NoRefundsImporter`: which `Validate` does the line inside `Import` call, and how could it know about the outer type?"
  - "The part that varies is one check on one payment. Declare an interface with a single method for it, and let the importer hold one (or a slice of them)."
  - "A function type with a method, like `http.HandlerFunc`, lets a plain function be a rule. A named integer type can be the limit rule."
```

```exercise
id: pool-config
title: "Make it idiomatic: a constructor with seven positional parameters"
prompt: |
  `NewPool` takes the address and six settings positionally, so every
  caller repeats the defaults and nobody can tell which `5*time.Second` is
  the dial timeout without counting commas. The file also holds the four
  places this service builds a pool, and the tests check what each one
  builds, so they stay green while you change the constructor's shape.

  Give `NewPool` the shape this lesson recommends for an internal
  constructor with a handful of callers: the address stays a positional
  argument, and the optional settings go in a config struct whose zero
  fields select the defaults written in `NewPool`'s doc comment (functional
  options also pass, if you prefer to defend them). Each call site should
  state only what differs from the defaults. Keep `Pool`'s fields as they
  are, and keep the validation.

  Done when the tests still pass and the checks are quiet: this exercise
  forbids any function in your file with four or more parameters.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"time"
    )

    // Pool hands out connections to one database.
    type Pool struct {
    	addr        string
    	maxConns    int
    	minIdle     int
    	dialTimeout time.Duration
    	idleTimeout time.Duration
    	maxLifetime time.Duration
    	appName     string
    }

    // NewPool returns a pool for the database at addr. The usual settings are
    // 10 connections, none kept idle, a 5s dial timeout, a 5m idle timeout and
    // a 1h maximum lifetime.
    func NewPool(addr string, maxConns, minIdle int, dialTimeout, idleTimeout, maxLifetime time.Duration, appName string) (*Pool, error) {
    	if addr == "" {
    		return nil, errors.New("pool: empty address")
    	}
    	if maxConns < 1 || minIdle < 0 || minIdle > maxConns {
    		return nil, fmt.Errorf("pool: need 0 <= minIdle <= maxConns and maxConns >= 1, got %d and %d", minIdle, maxConns)
    	}
    	return &Pool{
    		addr:        addr,
    		maxConns:    maxConns,
    		minIdle:     minIdle,
    		dialTimeout: dialTimeout,
    		idleTimeout: idleTimeout,
    		maxLifetime: maxLifetime,
    		appName:     appName,
    	}, nil
    }

    // The service's pools.

    // PrimaryPool serves API requests.
    func PrimaryPool() (*Pool, error) {
    	return NewPool("db-primary:5432", 50, 5, 5*time.Second, 5*time.Minute, time.Hour, "api")
    }

    // ReportsPool serves the nightly reports, which hold connections for minutes.
    func ReportsPool() (*Pool, error) {
    	return NewPool("db-replica:5432", 4, 0, 5*time.Second, 30*time.Minute, time.Hour, "reports")
    }

    // BatchPool serves the import jobs, which run far from the database.
    func BatchPool() (*Pool, error) {
    	return NewPool("db-primary:5432", 10, 0, 30*time.Second, 5*time.Minute, time.Hour, "batch")
    }

    // LocalPool is for development, with the usual settings.
    func LocalPool() (*Pool, error) {
    	return NewPool("localhost:5432", 10, 0, 5*time.Second, 5*time.Minute, time.Hour, "")
    }
test_file:
  go: |
    package exercise

    import (
    	"testing"
    	"time"
    )

    // settings is everything a Pool was configured with.
    type settings struct {
    	addr                                  string
    	maxConns, minIdle                     int
    	dialTimeout, idleTimeout, maxLifetime time.Duration
    	appName                               string
    }

    func check(t *testing.T, name string, build func() (*Pool, error), want settings) {
    	t.Helper()
    	p, err := build()
    	if err != nil {
    		t.Fatalf("%s() returned error %v, want a pool", name, err)
    	}
    	got := settings{p.addr, p.maxConns, p.minIdle, p.dialTimeout, p.idleTimeout, p.maxLifetime, p.appName}
    	if got != want {
    		t.Errorf("%s() built\n  %+v\nwant\n  %+v", name, got, want)
    	}
    }

    func TestPrimaryPool(t *testing.T) {
    	check(t, "PrimaryPool", PrimaryPool,
    		settings{"db-primary:5432", 50, 5, 5 * time.Second, 5 * time.Minute, time.Hour, "api"})
    }

    func TestReportsPoolKeepsIdleConnectionsLonger(t *testing.T) {
    	check(t, "ReportsPool", ReportsPool,
    		settings{"db-replica:5432", 4, 0, 5 * time.Second, 30 * time.Minute, time.Hour, "reports"})
    }

    func TestBatchPoolDialsWithALongerTimeout(t *testing.T) {
    	check(t, "BatchPool", BatchPool,
    		settings{"db-primary:5432", 10, 0, 30 * time.Second, 5 * time.Minute, time.Hour, "batch"})
    }

    func TestLocalPoolUsesTheUsualSettings(t *testing.T) {
    	check(t, "LocalPool", LocalPool,
    		settings{"localhost:5432", 10, 0, 5 * time.Second, 5 * time.Minute, time.Hour, ""})
    }
forbid:
  - pattern: 'func\s+\w+\s*\(([^()]*,){3,}'
    message: "A function with four or more positional parameters is the shape to replace: keep the address positional and move the optional settings into a config struct (or options)."
hints:
  - "Which settings does every caller have to pass today even when it wants the usual value? Those are the fields of your config struct."
  - "If the zero value of each field means \"use the default\", `NewPool(\"localhost:5432\", PoolConfig{})` is the whole development pool."
  - "Apply the defaults first, then overwrite with each non-zero field, then validate the result, so the check sees the values the pool will really use."
```

## Senior signals

- You explain embedding as promotion resolved at compile time, with the inner value as receiver, and predict that an embedded type's methods never see the outer type's "overrides".
- You replace a template-method hierarchy with a small interface held as a field, and reach for a function type with a method (`HandlerFunc`) for one-off implementations.
- You embed only when you mean the whole method set: interfaces in interfaces, decorators of an interface value, `bufio.ReadWriter`-style aggregates; you name the mutex.
- You know what embedding does beyond method calls: it freezes your API, hides methods from `go doc`, flattens and can hijack JSON, and drops ambiguous names silently.
- You choose between a config struct, functional options and a builder from the call sites and the docs, can say where Uber's and Google's guides differ, and do not write options for a constructor with two callers.
- You export fields that have no invariant, use `Owner`/`SetOwner` when there is one, and never write `GetOwner`.
- You treat the zero value as part of every type's API: you make it safe by default, make it a named invalid state, or make it fail loudly, because "call the constructor" is not enforced.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    type Base struct{}

    func (Base) Name() string    { return "base" }
    func (b Base) Greet() string { return "hello from " + b.Name() }

    type Child struct{ Base }

    func (Child) Name() string { return "child" }

    func main() {
    	fmt.Println(Child{}.Greet())
    }
    ```
  options: ["It does not compile: `Child` has no method `Greet`", "It does not compile: `Name` is ambiguous", "`hello from child`", "`hello from base`"]
  answer: 3
  explanation: >-
    Greet is promoted from Base, so Child{}.Greet() is Child{}.Base.Greet(), and inside it b has static type Base. b.Name() is resolved at compile time to Base.Name; nothing in b refers to the Child around it. Child.Name is at depth 0 and Base.Name at depth 1, so there is no ambiguity, and Greet is legal through promotion. A Python subclass would print "hello from child" because self is the whole object.
- q: |-
    What does this print?

    ```go
    type Audit struct {
    	Actor string    `json:"actor"`
    	At    time.Time `json:"at"`
    }

    type Login struct {
    	Audit
    	Method string `json:"method"`
    }

    func main() {
    	at := time.Date(2026, 12, 13, 9, 30, 0, 0, time.UTC)
    	b, _ := json.Marshal(Login{Audit{"ada", at}, "sso"})
    	fmt.Println(string(b))
    }
    ```
  options: ["`{\"Audit\":{\"actor\":\"ada\",\"at\":\"2026-12-13T09:30:00Z\"},\"method\":\"sso\"}`", "`{\"actor\":\"ada\",\"at\":\"2026-12-13T09:30:00Z\",\"method\":\"sso\"}`", "`{\"method\":\"sso\"}`", "`\"2026-12-13T09:30:00Z\"`"]
  answer: 1
  explanation: >-
    encoding/json flattens an embedded struct: its exported fields are encoded as if they were the outer struct's. There is no "Audit" key unless the embedded field has a JSON tag. The bare timestamp would be the answer if Login embedded time.Time itself, whose MarshalJSON would be promoted; here time.Time is a named field of Audit, so Audit has no MarshalJSON to promote.
- q: |-
    What happens when this runs?

    ```go
    type Clock interface {
    	Now() time.Time
    	Since(t time.Time) time.Duration
    }

    // fixedClock is a test fake that only needed Now.
    type fixedClock struct {
    	Clock
    	t time.Time
    }

    func (f fixedClock) Now() time.Time { return f.t }

    func main() {
    	var c Clock = fixedClock{t: time.Unix(0, 0)}
    	fmt.Println(c.Since(c.Now()))
    }
    ```
  options: ["It panics with a nil pointer dereference", "It does not compile: `fixedClock` does not implement `Since`", "It prints `0s`", "It prints the time elapsed since 1970"]
  answer: 0
  explanation: >-
    Embedding Clock promotes Since into fixedClock's method set, so the assignment compiles. But the embedded Clock field is a nil interface, and the promoted Since calls a method on it, which panics with a nil pointer dereference at run time. Embedding an interface to satisfy it without implementing every method trades a compile error for a run-time panic.
- q: |-
    A reviewer reads this type. Which change do they ask for?

    ```go
    type Repo struct {
    	owner string
    }

    func (r *Repo) GetOwner() string { return r.owner }

    func (r *Repo) SetOwner(name string) error {
    	if name == "" {
    		return errors.New("repo: empty owner")
    	}
    	r.owner = name
    	return nil
    }
    ```
  options: ["Give `GetOwner` a value receiver, since it does not mutate", "Rename `GetOwner` to `Owner` and keep the field unexported", "Rename `SetOwner` to `UpdateOwner`, since it can fail", "Export the field as `Owner` and delete both methods"]
  answer: 1
  explanation: >-
    SetOwner protects an invariant (the owner is never empty), so the field must stay unexported and the accessors are justified. Effective Go's "Getters" section and Google's decisions both say the getter is Owner, not GetOwner; the setter keeps the Set prefix. Exporting the field would let any caller set an empty owner. Mixing value and pointer receivers on one type is what Go Code Review Comments warns against.
- q: >-
    An internal package has `func NewIndexer(dir string, workers int, batch int, flush time.Duration, log *slog.Logger) *Indexer`, called from two places in the same service. A colleague proposes rewriting it with functional options (`WithWorkers`, `WithBatch`, `WithFlush`, `WithLogger`). What does this course recommend?
  options: ["Keep `dir` positional and move the other settings into a config struct", "Accept: options are the idiomatic way to pass optional settings", "Use a builder, so each setting is validated as it is set", "Keep all five positional parameters, since there are only two callers"]
  answer: 0
  explanation: >-
    Four settings passed positionally (two adjacent ints) invite swapped arguments, so the signature should change; but for an internal constructor with two callers, functional options are four exported functions and a type to save one struct literal. A config struct with zero-means-default fields is the standard library's shape and Google's suggested first choice; options earn their code in widely used public APIs where most callers pass none. A builder cannot report an error until Build, so it validates later, not earlier.
```
