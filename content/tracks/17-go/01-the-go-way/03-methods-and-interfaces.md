---
slug: methods-and-interfaces
title: "Methods and interfaces: duck typing the compiler checks"
description: Choose value or pointer receivers by the rules reviewers apply, read method-set errors, let the consumer declare the small interface it needs, return concrete types and know the exceptions, avoid the nil-interface trap, use type assertions and any sparingly, and know what an interface call costs, measured.
minutes: 50
difficulty: medium
tags: [go, golang, interfaces, methods, receivers, method-sets, nil-interface, any, staticcheck, languages]
---
A Python service sends notifications. Its authors wrote the contract first, as an abstract base class, and implemented it once:

```python
from abc import ABC, abstractmethod


class Notifier(ABC):
    @abstractmethod
    def send(self, to: str, msg: str) -> None: ...

    @abstractmethod
    def send_bulk(self, to: list[str], msg: str) -> None: ...

    @abstractmethod
    def sent(self) -> int: ...

    @abstractmethod
    def close(self) -> None: ...


class EmailNotifier(Notifier):
    def __init__(self, host: str):
        self.host = host
        self._sent = 0

    def send(self, to: str, msg: str) -> None:
        # deliver through self.host
        self._sent += 1

    # send_bulk, sent and close follow


def welcome(notifier: Notifier, email: str) -> None:
    notifier.send(email, "Welcome aboard")
```

The first-month Go port keeps the shape. The interface is declared beside its implementation, the constructor returns the interface, and the methods take their receiver by value because that is what a Python method's `self` looks like:

```go
// Notifier is everything a notifier can do, like the Python ABC.
type Notifier interface {
	Send(to, msg string) error
	SendBulk(to []string, msg string) error
	Sent() int
	Close() error
}

type EmailNotifier struct {
	host string
	sent int
}

func NewEmailNotifier(host string) Notifier {
	return EmailNotifier{host: host}
}

func (n EmailNotifier) Send(to, msg string) error {
	if to == "" {
		return errors.New("no recipient")
	}
	n.sent++ // deliver through n.host, then count it
	return nil
}
```

`Welcome` asks for a `Notifier` though it calls one method, so its test needs a mock with all four:

```go
// Welcome is the consumer. It sends one message, but asks for a Notifier.
func Welcome(n Notifier, email string) error {
	return n.Send(email, "Welcome aboard")
}

// mockNotifier is what Welcome's test needs: all four methods, to test one.
type mockNotifier struct{ to []string }

func (m *mockNotifier) Send(to, msg string) error {
	m.to = append(m.to, to)
	return nil
}
func (m *mockNotifier) SendBulk(to []string, msg string) error { return nil }
func (m *mockNotifier) Sent() int                              { return len(m.to) }
func (m *mockNotifier) Close() error                           { return nil }
```

It compiles and its test passes, because the test checks the mock. Send two welcomes through the real notifier and ask how many it sent:

```text
sent: 0
mock saw: [cy@example.com]
```

The count is zero. `Send` incremented a copy of the notifier, and the copy was thrown away when `Send` returned. staticcheck reports exactly that, `notifier_port.go:32:2: ineffective assignment to field EmailNotifier.sent (SA4005)`, and a reviewer adds three more comments: the interface belongs to the code that uses it, not the code that implements it; `Welcome` needs one method, not four; and `NewEmailNotifier` should return the concrete type so callers can see what it is.

This lesson covers the rules behind those comments: what a receiver is, why some values do not satisfy some interfaces, why Go's interfaces are best declared by their consumers, and what it costs to call through one. It assumes the interface mechanics in [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) (the two-word interface value, the itab). Measurements are from Go 1.27.1 on a 32-thread Ryzen 9 9950X3D under WSL2.

## A receiver is a parameter

Python's `self` is a reference to the object, so a method that assigns `self._sent` changes the object. Go's receiver is an ordinary parameter, written before the method name, and Go passes parameters by value. A value receiver `(n EmailNotifier)` receives a copy of the struct, exactly as [Zero values and composite types](/learn/go/the-go-way/zero-values-and-composite-types) traced for assignment. A pointer receiver `(n *EmailNotifier)` receives the address, and writes through it reach the caller's value. Go Code Review Comments, "Receiver Names", says it in so many words: "the receiver of a method is just another parameter".

The choice is the most common receiver question in review, and Go Code Review Comments, "Receiver Type", gives the rules. Paraphrased, with the reason for each:

- **The method mutates the receiver: pointer.** "If the method needs to mutate the receiver, the receiver must be a pointer." The port broke this one.
- **The struct contains a `sync.Mutex` or similar: pointer**, "to avoid copying". A copied mutex is a different lock.
- **The struct is large: pointer.** The test it gives: imagine passing all the fields as arguments; "If that feels too large, it's also too large for the receiver."
- **Small, naturally a value, no mutable fields or pointers** (`time.Time` is the example): value. So are maps, functions and channels ("don't use a pointer to them") and slices that the method does not reslice or reallocate.
- **Do not mix.** "Don't mix receiver types. Choose either pointers or struct types for all available methods."
- **"Finally, when in doubt, use a pointer receiver."**

Google's style decisions, "Receiver type", lists the same cases and adds the priority: "Correctness wins over speed or simplicity." It also warns that "there is a lot of misinformation about whether passing a value or a pointer to a function can affect performance" and asks for a benchmark before anyone chooses a value receiver for speed.

The mutex rule deserves its own example, because the bug passes tests. A value receiver on a type holding a lock and a map:

```go
// Stats counts hits per path. It is meant to be safe for concurrent use.
type Stats struct {
	mu   sync.Mutex
	hits map[string]int
}

// Hit has a value receiver: it locks a copy of the mutex, so two
// concurrent calls do not exclude each other, while the map they both
// write is shared.
func (s Stats) Hit(path string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.hits[path]++
}
```

A single call "works": the map is a handle, so the copy writes the shared table and the count goes up. Under load, each call locks its own copy of the mutex, two goroutines write the map at once, and the process dies with `fatal error: concurrent map writes`. `go vet` sees it before you ship:

```text
$ go vet copied_lock.go
copied_lock.go:17:9: Hit passes lock by value: command-line-arguments.Stats contains sync.Mutex
```

Why "do not mix"? A type with some value and some pointer methods has two different method sets (the next section), so a value of the type satisfies some interfaces and not others; and readers must check each method to know whether it can change the receiver. Choose one kind per type. In practice that means pointer receivers for any struct with state, and value receivers for small immutable values such as `time.Time`, IDs and money amounts.

## Method sets and addressability

The specification's section "Method sets" gives the rule: the method set of a type `T` contains the methods declared with receiver `T`; the method set of `*T` contains the methods declared with receiver `*T` *and* `T`. An interface is satisfied by a type whose method set includes the interface's methods. So once `Allow` has a pointer receiver, a `Window` value no longer satisfies an interface that requires `Allow`:

```go fails
func main() {
	var w Window
	w.Allow() // fine: w is addressable, so this is (&w).Allow()

	var a Allower = Window{Limit: 2}
	windows := map[string]Window{"ana": {Limit: 2}}
	windows["ana"].Allow()
	_ = a
}
```

```text
./method_set.fails.go:22:18: cannot use Window{…} (value of struct type Window) as Allower value in variable declaration: Window does not implement Allower (method Allow has pointer receiver)
./method_set.fails.go:24:17: cannot call pointer method Allow on Window
```

The rule is not arbitrary. An interface value holds a copy of whatever was stored in it, and that copy is not addressable: nothing outside the interface can see it. If the language let you call a pointer method on it, the method would mutate a hidden copy and the caller would never see the change, which is the port's bug made silent by the type system. So Go refuses. The same reasoning explains the second error: a map element is not addressable (the map may move it when it grows), so there is no address to pass.

And `w.Allow()` on a local variable compiles because the specification's section "Calls" makes it shorthand: if `w` is addressable and `&w`'s method set contains `Allow`, then `w.Allow()` means `(&w).Allow()`. A variable, a pointer dereference, a slice element and a field of an addressable struct are addressable; a map element, a function's return value and a value inside an interface are not. That shorthand is why receiver mistakes surface late: calls on local variables work either way, and the compile error appears only when the value goes into an interface or a map.

## Implicit satisfaction: the consumer declares the interface

Python's duck typing checks at run time that an object has the method you call; an `ABC` adds a nominal declaration on top. Go's interfaces are duck typing checked at compile time, with no declaration on the implementing side at all. A type satisfies an interface by having its methods. That one property moves the interface from the producer to the consumer.

Here is the port as a Go engineer writes it. The notifier is a concrete type with pointer receivers and no interface. The package that welcomes users declares, next to `Welcome`, the one method `Welcome` calls:

```go
// A sender delivers one message to one recipient.
type sender interface {
	Send(to, msg string) error
}

// Welcome sends a new user their welcome message.
func Welcome(s sender, email string) error {
	return s.Send(email, "Welcome aboard")
}
```

The test's fake has one method:

```go
type fakeSender struct{ to []string }

func (f *fakeSender) Send(to, msg string) error {
	f.to = append(f.to, to)
	return nil
}
```

```text
sent: 2
fake saw: [cy@example.com]
```

`*EmailNotifier` satisfies `sender` without importing it or knowing it exists. So does an SMS notifier written next year, a type in a third-party library, and the fake. Nobody had to coordinate. Go Code Review Comments, "Interfaces", states the rules this enables: Go interfaces "generally belong in the package that uses values of the interface type, not the package that implements those values"; "Do not define interfaces on the implementor side of an API 'for mocking'; instead, design the API so that it can be tested using the public API of the real implementation"; and "Do not define interfaces before they are used". Google's style decisions, "Interfaces", agrees: "The consumer of the interface should define it (not the package implementing the interface), ensuring it includes only the methods they actually use."

Small is the other half. "The bigger the interface, the weaker the abstraction" is a Go Proverb, and the standard library's best-known interfaces are its proof. `io.Reader` is one method, `Read(p []byte) (n int, err error)`, and `io.Writer` is one, `Write`. Files, network connections, gzip streams, HTTP bodies, `bytes.Buffer`, hashes and `strings.Reader` all satisfy one or both, so `io.Copy` works between any two of them. A four-method `Notifier` has one implementation and one mock; a one-method `sender` has every type that can send.

## Accept interfaces, return structs

The saying has an author. Jack Lindamood had been giving it in code reviews and explained it in ["What 'accept interfaces, return structs' means in Go"](https://cep.dev/posts/what-accept-interfaces-return-structs-means-in-go/) (2016). His argument is an asymmetry. A function's author knows exactly what it returns, so returning an interface "to let users focus on the API" is an abstraction nobody needed: with implicit interfaces, "the public functions of the returned struct become that API". But the author cannot know what callers will want to pass in (a caller may need to wrap your database struct, or fake it), so the input is where an interface pays. Google's decisions page now carries the adage as "Accept Interfaces, Return Concrete Types".

Returning the concrete type protects two things. The caller gets everything the type offers: `NewEmailNotifier` returning `*EmailNotifier` lets a caller call `Sent`, read the docs of the real type, and jump to its code in an editor, then still pass it to any function that takes a `sender`. And the producer can grow: adding a method to `*EmailNotifier` breaks nobody, while adding a method to an exported interface breaks every type outside the package that implemented it, including every mock.

It is a default, not a law, and the exceptions are specific:

- **`error`.** Always return the `error` interface, never a concrete error type, for the reason in the next section.
- **Several implementations chosen at run time.** `net.Dial` returns a `net.Conn` because the network argument picks TCP, UDP or a Unix socket; `sha256.New` returns `hash.Hash`; `os.DirFS` returns `fs.FS`; `io.MultiReader` and `io.LimitReader` return `io.Reader`. The concrete types are unexported details that may change.
- **Encapsulation on purpose.** Google's best practices, "Interfaces", describes returning `io.Reader` from a rate-limited reader so that callers cannot call an exported `Refill` method meant for an internal coordinator, with the caution: "Do not rotely encapsulate without reason."
- **The interface is the product.** `io.Writer` and `hash.Hash` are declared by their producers because many implementations share one documented contract.

The standard library also shows the default: `bufio.NewReader`, `gzip.NewReader`, `os.Open` and `http.NewRequest` all return concrete pointers.

## Interface values and the nil trap

An interface value is a pair: a dynamic type and a value of that type (the essentials lesson shows the two machine words, an itab pointer and a data pointer). The interface is `nil` only when both are absent. Assigning a nil `*SendError` to an `error` produces a pair whose type is `*SendError` and whose value is a nil pointer, and that pair is not equal to `nil`. The classic route is a helper that returns a concrete pointer type:

```go
// validate returns nil when the address is fine.
func validate(to string) *SendError {
	if to == "" {
		return &SendError{To: to}
	}
	return nil
}

// send converts validate's typed nil into a non-nil error.
func send(to string) error {
	return validate(to)
}

func main() {
	if err := send("ana@example.com"); err != nil {
		fmt.Printf("failed: %v (%T)\n", err, err)
	}
}
```

```text
failed: <nil> (*main.SendError)
```

Every send now "fails", and the log says `<nil>`. The [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) lesson traces the same bug through a variable. The design rule that prevents it is the first exception above: a function that can fail returns `error`, and its helpers do too, so no concrete pointer type ever meets an interface on the way out. Return the literal `nil` on success. Callers that need the concrete type ask for it with `errors.As`. staticcheck's SA4023 catches many cases, because it can see that `send` never returns a nil interface:

```text
nil_trap.go:23:37: this comparison is always true (SA4023)
	nil_trap.go:23:12: the lhs of the comparison is the 1st return value of this function call
	nil_trap.go:18:6: command-line-arguments.send never returns a nil interface value
```

## Type assertions, type switches and `any`

A type assertion `x.(T)` gets the concrete value, or a narrower interface, back out of an interface. The one-result form panics on the wrong type; the comma-ok form reports instead. Asserting to another *interface* is the legitimate everyday use: checking for an optional capability. `io.WriteString` does it to use a writer's `WriteString` method when there is one:

```go
var w io.Writer = os.Stdout
if sw, ok := w.(io.StringWriter); ok { // comma-ok: a missing method is not a panic
	sw.WriteString("os.Stdout can write strings directly\n")
}

var cw countingWriter
w = &cw
_, ok := w.(io.StringWriter)
fmt.Println("countingWriter is a StringWriter:", ok)
io.WriteString(w, "hello") // falls back to Write([]byte("hello"))
fmt.Println(cw.n)

var r io.Reader = strings.NewReader("x")
f := r.(*os.File) // the one-result form panics on the wrong type
_ = f
```

```text
os.Stdout can write strings directly
countingWriter is a StringWriter: false
5
panic: interface conversion: io.Reader is *strings.Reader, not *os.File
```

`io.Copy` checks for `WriterTo` and `ReaderFrom` the same way, and a streaming HTTP handler checks its `ResponseWriter` for `http.Flusher`. Use the one-result form only where a wrong type is a programmer error.

A type switch over *concrete* types is different, and in review it usually means a method is missing:

```go
// recipient is the habit: every new channel means editing this switch,
// and forgetting to is a run-time "unknown", not a compile error.
func recipient(ch any) string {
	switch c := ch.(type) {
	case Email:
		return c.Addr
	case SMS:
		return c.Number
	default:
		return "unknown"
	}
}

// The idiom: the behaviour is a method, and the compiler checks every type.
type channel interface{ Recipient() string }

func (e Email) Recipient() string { return e.Addr }
func (s SMS) Recipient() string   { return s.Number }
func (p Push) Recipient() string  { return p.DeviceID }
```

`recipient(Push{…})` returns `"unknown"`: the switch was not updated when `Push` was added. With the method, a `Push` without `Recipient` cannot be passed as a `channel` at all. Type switches remain right where the set of types is closed and owned by one package (an AST, the message types of a protocol you define) and for decoding into `any` at a boundary.

`any` (an alias for `interface{}` since Go 1.18; Google's decisions, "Use any", says to prefer the new spelling) is the interface with no methods, so every type satisfies it, and it tells the reader and the compiler nothing. The Go Proverb is "interface{} says nothing." Reviewers push back on `any` in a signature because it moves type checking to run time: every caller can pass anything, and the callee needs a type switch and an error path for the types it did not expect. Before Go 1.18 it was the only way to write a container; now a type parameter usually says what `any` cannot, and the generics lesson in the next module covers when.

## Two tools for tests and for guarantees

**Partial fakes by embedding an interface.** When a test needs to replace one method of a wide interface that someone else defined, a struct that embeds the interface has every method; you override the ones the test needs:

```go
// fullDisk embeds the interface, so it has every method; it overrides only
// Save. Calling any other method dereferences the nil embedded value.
type fullDisk struct{ UserStore }

func (fullDisk) Save(User) error { return errors.New("disk full") }
```

`rename(fullDisk{}, u, "Ana")` returns `disk full` without a four-method fake. The price is that a method you did not override panics with a nil dereference if the code under test calls it, which is acceptable in a test and a reason never to do this in production code. If you find yourself doing it often for your own interfaces, they are too wide.

**Compile-time assertions.** `var _ I = (*T)(nil)` makes the compiler check that `*T` satisfies `I` without creating anything. Effective Go, "Interface checks", explains when it is worth writing: when nothing in the package converts `T` to `I`, so a mistake would go unnoticed, as with a type meant to satisfy `json.Marshaler`, which the encoder discovers only at run time:

```go
package notify

import "encoding/json"

// RawEvent is written to JSON as is.
type RawEvent []byte

func (e RawEvent) MarshalJSON() ([]byte, error) { return e, nil }

// Nothing in this package converts a RawEvent to json.Marshaler, so only
// this line makes the compiler check that it is one.
var _ json.Marshaler = RawEvent(nil)
```

It also says what not to do: "Don't do this for every type that satisfies an interface", since such declarations are for when "there are no static conversions already present in the code, which is a rare event."

## What an interface call costs

A call through an interface loads the method's address from the itab and calls it indirectly. The real cost is what the compiler cannot do across that indirection: inline the method. Measured by calling a one-line `Add` method 1,000 times per operation with `testing.Benchmark`, three runs:

| Call | ns per call |
|---|---|
| Direct, method inlined | 0.31 to 0.32 |
| Direct, inlining forbidden (`//go:noinline`) | 1.58 to 1.66 |
| Through an interface | 1.36 to 1.48 |
| Through a type parameter (`T` a pointer type) | 1.45 to 1.64 |

An interface call costs the same as a direct call that is not inlined: about a nanosecond more than an inlined one, all of it lost inlining. The generic version is no faster, because Go compiles generic functions once per "GC shape", and all pointer types share one, so the method is reached through a dictionary. The compiler can also devirtualize an interface call when it can see the concrete type, and profile-guided optimisation does so for hot call sites.

When does a nanosecond matter? In a loop of millions of calls to a method that does almost nothing: a comparator in a sort, a per-byte `Read`. Everywhere else (any method that does I/O, allocates or takes a lock) it is noise. Choose interfaces for design reasons and measure before removing one for speed.

## What the community settled on, and where it still argues

Settled: receivers chosen by mutation, locks and size, one kind per type; interfaces small; `error` returned as `error`; constructors return concrete types by default; `any` only at genuine boundaries.

Still argued, in nearly every Go team:

- **Interfaces on the producer side for testability.** Mock generators such as `mockgen` (from the `go.uber.org/mock` project) generate a mock from an interface, and teams that use them tend to declare an interface beside every service so that there is something to generate from. Go Code Review Comments and both of Google's style documents say not to, and to test through the real implementation or a consumer-side interface. The producer-side camp's real argument is convenience: one interface and one generated mock instead of a small interface in each consumer. Google's best practices concede part of it ("Prevent interface bloat": many packages each declaring an identical interface is its own burden). This course's position: declare the interface in the consumer, unexported, with the methods it calls, and write a small hand fake; export an interface from the producer only when it is the product or when many consumers genuinely need the same wide contract.
- **How early to introduce an interface.** One side writes interfaces from day one "to keep options open"; the other waits for a second implementation. Lindamood's essay quotes the rule this course follows: abstract things "when you actually need them, never when you just foresee that you need them". The need arrives when a second implementation exists, or when a consumer's test must replace something slow or non-deterministic (a network service, a clock). Because satisfaction is implicit, adding the interface later costs a few lines in the consumer and nothing in the producer: there is no `implements` to retrofit.

## When to break the rule

- **Value receivers that look like mutation.** A method on a small value type that returns a modified copy (`t.Add(d)` returning a new `time.Time`) is a value receiver by design: the type is immutable.
- **Mixed receivers in the standard library.** A few types mix, usually for historical reasons or because a value type gains one pointer method such as `UnmarshalJSON`, which must write. Follow consistency in new code; do not "fix" an exported type's receivers, since that changes its method set and can break callers.
- **A producer-side interface.** When the interface is the product (`io.Writer`), when it breaks an import cycle (Google's best practices call this a signal to check the package structure), or when one package returns one of several implementations.
- **`any` at a boundary.** Decoding unknown JSON, a logging API (`slog` takes `...any`), `fmt`. Keep it at the edge and convert to real types immediately.

## How it fails in production

**A counter that never moves.** Symptom: a metric, a retry count or a rate limit stays at zero, or a limiter never refuses anyone. Diagnosis: the method that updates the state has a value receiver; staticcheck's SA4005 reports "ineffective assignment to field". Fix: pointer receivers for every method of the type, and store the value where the pointer reaches it (a map of pointers, or read-modify-write).

**`concurrent map writes` from a type with a mutex.** Symptom: the process crashes under load in code that "locks everything". Diagnosis: a value receiver copies the mutex, so each call holds its own lock; `go vet` reports "passes lock by value". Fix: pointer receivers on any type with a lock, and `go vet` in CI.

**Every request fails with `<nil>`.** Symptom: handlers log errors for requests that succeeded, and the logged error prints as `<nil>`. Diagnosis: a helper returns a concrete error pointer type and a typed nil reaches an `error`; SA4023 often flags the comparison. Fix: return `error` from every function in the chain, and literal `nil` on success.

**Adding one method breaks forty files.** Symptom: a small change to a service needs edits to every mock in the codebase. Diagnosis: a wide producer-side interface that every consumer and every generated mock must implement. Fix: consumer-side interfaces with the methods each consumer calls, so adding a method to the concrete type breaks nobody.

## What a reviewer flags

- **A value receiver on a method that assigns a field.** Fix: pointer receiver; SA4005 reports it.
- **A value receiver on a type with a mutex.** Fix: pointer receivers throughout; `go vet` reports it.
- **Mixed value and pointer receivers on one type.** Fix: choose one kind.
- **An interface declared beside its only implementation, or returned by its constructor.** Fix: return the concrete type; let consumers declare what they call.
- **A parameter typed as a wide interface when the function calls one method.** Fix: a one- or two-method interface in the consumer.
- **A function returning `*MyError` instead of `error`.** Fix: return `error`; callers use `errors.As`.
- **A type switch over concrete types that grows with each new type.** Fix: a method and an interface.
- **`any` in a signature where the types are known.** Fix: the real type, or a type parameter.
- **`var _ I = (*T)(nil)` everywhere.** Fix: keep it only where nothing else converts `T` to `I`.

## Exercises

```exercise
id: the-window-that-never-fills
title: "Fix it: a rate limiter that never refuses anyone"
prompt: |
  `Window` is meant to let at most `Limit` requests through until it is
  reset, and `Limiter` keeps one window per client. Neither ever refuses a
  request: every method works on a copy of the window it was called on.

  Fix it so a window counts what it allows, `Reset` empties it, `Burst`
  works through the `Allower` interface, and the limiter refuses a client
  that is over its limit while counting each client separately. The
  receiver change alone is not enough: follow where each `Window` lives,
  in the interface assertion and in the limiter's map, and make every
  call reach the window it is meant to change. Keep the compile-time
  assertion that a window can be used as an `Allower`, in whatever form
  is now true.

  Done when the tests pass and staticcheck is quiet (SA4005 reports the
  assignments that are lost).
languages: [go]
starter:
  go: |
    package exercise

    // An Allower decides whether one more request may proceed.
    type Allower interface {
    	Allow() bool
    }

    // A Window lets at most Limit requests through until it is reset.
    type Window struct {
    	Limit int
    	used  int
    }

    // Allow reports whether one more request fits, and counts it if so.
    func (w Window) Allow() bool {
    	if w.used >= w.Limit {
    		return false
    	}
    	w.used++
    	return true
    }

    // Remaining reports how many more requests the window will allow.
    func (w Window) Remaining() int {
    	return w.Limit - w.used
    }

    // Reset empties the window.
    func (w Window) Reset() {
    	w.used = 0
    }

    // A Window can be used wherever an Allower is expected.
    var _ Allower = Window{}

    // A Limiter keeps one window per client, each with the same limit.
    type Limiter struct {
    	limit   int
    	windows map[string]Window
    }

    // NewLimiter returns a Limiter that allows limit requests per client.
    func NewLimiter(limit int) *Limiter {
    	return &Limiter{limit: limit, windows: make(map[string]Window)}
    }

    // Allow reports whether client may make one more request.
    func (l *Limiter) Allow(client string) bool {
    	w, ok := l.windows[client]
    	if !ok {
    		w = Window{Limit: l.limit}
    		l.windows[client] = w
    	}
    	return w.Allow()
    }

    // Burst calls a.Allow n times and reports how many calls were allowed.
    func Burst(a Allower, n int) int {
    	allowed := 0
    	for range n {
    		if a.Allow() {
    			allowed++
    		}
    	}
    	return allowed
    }
test_file:
  go: |
    package exercise

    import "testing"

    func TestWindowAllowsUpToItsLimit(t *testing.T) {
    	w := &Window{Limit: 2}
    	got := []bool{w.Allow(), w.Allow(), w.Allow()}
    	if got[0] != true || got[1] != true || got[2] != false {
    		t.Errorf("three Allow calls on a window of 2 = %v, want [true true false]", got)
    	}
    }

    func TestWindowRemainingCountsDown(t *testing.T) {
    	w := &Window{Limit: 3}
    	w.Allow()
    	if got := w.Remaining(); got != 2 {
    		t.Errorf("Remaining after one Allow on a window of 3 = %d, want 2", got)
    	}
    }

    func TestResetEmptiesTheWindow(t *testing.T) {
    	w := &Window{Limit: 1}
    	w.Allow()
    	w.Reset()
    	if !w.Allow() {
    		t.Error("Allow after Reset = false, want true")
    	}
    }

    func TestBurstThroughTheInterface(t *testing.T) {
    	if got := Burst(&Window{Limit: 3}, 5); got != 3 {
    		t.Errorf("Burst(&Window{Limit: 3}, 5) = %d, want 3", got)
    	}
    }

    func TestLimiterRefusesAClientBeyondTheLimit(t *testing.T) {
    	l := NewLimiter(2)
    	got := []bool{l.Allow("ana"), l.Allow("ana"), l.Allow("ana")}
    	if got[0] != true || got[1] != true || got[2] != false {
    		t.Errorf("three Allow(%q) calls with a limit of 2 = %v, want [true true false]", "ana", got)
    	}
    }

    func TestLimiterCountsEachClientSeparately(t *testing.T) {
    	l := NewLimiter(1)
    	l.Allow("ana")
    	if !l.Allow("bo") {
    		t.Errorf("Allow(%q) after one request from %q = false, want true", "bo", "ana")
    	}
    	if l.Allow("ana") {
    		t.Errorf("second Allow(%q) with a limit of 1 = true, want false", "ana")
    	}
    }
hints:
  - "A method that changes its receiver needs a pointer receiver. Change all of Window's methods, so its method set is consistent."
  - "The compiler will then reject `var _ Allower = Window{}`: a Window value's method set no longer contains Allow. What type does?"
  - "`w, ok := l.windows[client]` copies the window out of the map. Either keep pointers in the map, or write the window back after calling Allow."
```

```exercise
id: a-store-the-consumer-can-fake
title: "Make it idiomatic: return the store, accept what you call"
prompt: |
  This user store was ported from a Python abstract base class, and every
  test passes. `Store` is a five-method interface declared beside its only
  implementation, `NewStore` returns the interface, the store holds `any`,
  and `Greeting`, which only reads one user, takes the whole interface and
  needs a type switch to get a `User` back out.

  Rewrite it the way a Go reviewer expects. `Store` becomes the concrete,
  exported type that `NewStore` returns, holding `User` values. `Greeting`
  accepts a small interface, declared next to it, with only the method it
  calls. Keep the behaviour, the names `Store`, `NewStore`, `Greeting`,
  `User` and `ErrNotFound`, and the method names the tests call.

  Done when the tests still pass and the checks are quiet. This exercise
  forbids, in your file: `any` (or `interface{}`); an interface with three
  or more methods; and `NewStore` returning an interface or an unexported
  type.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"errors"
    	"fmt"
    	"sort"
    )

    // ErrNotFound is returned, wrapped, when no user has the requested ID.
    var ErrNotFound = errors.New("user not found")

    // A User is an account holder.
    type User struct {
    	ID   string
    	Name string
    }

    // Store is everything a user store can do, declared up front like a
    // Python abstract base class, so that callers can mock it.
    type Store interface {
    	Put(id string, v any)
    	Get(id string) (any, error)
    	Delete(id string)
    	IDs() []string
    	Len() int
    }

    type memStore struct {
    	data map[string]any
    }

    // NewStore returns an empty in-memory Store.
    func NewStore() Store {
    	return &memStore{data: make(map[string]any)}
    }

    func (m *memStore) Put(id string, v any) { m.data[id] = v }

    func (m *memStore) Get(id string) (any, error) {
    	v, ok := m.data[id]
    	if !ok {
    		return nil, fmt.Errorf("%q: %w", id, ErrNotFound)
    	}
    	return v, nil
    }

    func (m *memStore) Delete(id string) { delete(m.data, id) }

    func (m *memStore) IDs() []string {
    	ids := make([]string, 0, len(m.data))
    	for id := range m.data {
    		ids = append(ids, id)
    	}
    	sort.Strings(ids)
    	return ids
    }

    func (m *memStore) Len() int { return len(m.data) }

    // Greeting returns the greeting for the user with the given ID. It only
    // ever reads from the store.
    func Greeting(s Store, id string) (string, error) {
    	v, err := s.Get(id)
    	if err != nil {
    		return "", err
    	}
    	switch u := v.(type) {
    	case User:
    		return "Hello, " + u.Name, nil
    	case *User:
    		return "Hello, " + u.Name, nil
    	default:
    		return "", fmt.Errorf("%q: not a user: %T", id, v)
    	}
    }
test_file:
  go: |
    package exercise

    import (
    	"errors"
    	"slices"
    	"testing"
    )

    func TestGreetingForAStoredUser(t *testing.T) {
    	s := NewStore()
    	s.Put("u1", User{ID: "u1", Name: "Ana"})
    	got, err := Greeting(s, "u1")
    	if got != "Hello, Ana" || err != nil {
    		t.Errorf("Greeting(s, %q) = %q, %v; want %q, nil", "u1", got, err, "Hello, Ana")
    	}
    }

    func TestGreetingForAMissingUser(t *testing.T) {
    	got, err := Greeting(NewStore(), "u9")
    	if got != "" || !errors.Is(err, ErrNotFound) {
    		t.Errorf("Greeting(s, %q) = %q, %v; want \"\" and an error wrapping ErrNotFound", "u9", got, err)
    	}
    }

    func TestIDsAreSorted(t *testing.T) {
    	s := NewStore()
    	for _, id := range []string{"u3", "u1", "u2"} {
    		s.Put(id, User{ID: id})
    	}
    	if got, want := s.IDs(), []string{"u1", "u2", "u3"}; !slices.Equal(got, want) {
    		t.Errorf("IDs() = %q, want %q", got, want)
    	}
    }

    func TestDeleteRemovesAUser(t *testing.T) {
    	s := NewStore()
    	s.Put("u1", User{ID: "u1", Name: "Ana"})
    	s.Put("u2", User{ID: "u2", Name: "Bo"})
    	s.Delete("u1")
    	s.Delete("u7") // not stored: nothing happens
    	if got := s.Len(); got != 1 {
    		t.Errorf("Len() after deleting one of two users = %d, want 1", got)
    	}
    	if _, err := Greeting(s, "u1"); !errors.Is(err, ErrNotFound) {
    		t.Errorf("Greeting for a deleted user: error = %v, want ErrNotFound", err)
    	}
    }

    func TestPutReplacesAUser(t *testing.T) {
    	s := NewStore()
    	s.Put("u1", User{ID: "u1", Name: "Ana"})
    	s.Put("u1", User{ID: "u1", Name: "Anna"})
    	if got, _ := Greeting(s, "u1"); got != "Hello, Anna" {
    		t.Errorf("Greeting after replacing the user = %q, want %q", got, "Hello, Anna")
    	}
    }
forbid:
  - pattern: '\bany\b|interface\s*\{\s*\}'
    message: "The store holds users: say so in the types, and the type switch in Greeting disappears."
  - pattern: 'interface\s*\{(\s*\w+\([^\n]*\n){3,}'
    message: "The bigger the interface, the weaker the abstraction: declare only the method the consumer calls."
  - pattern: 'func\s+NewStore\([^)]*\)\s+Store\b'
    message: "Return the concrete type: callers get its full API, and it can grow without breaking them."
  - pattern: 'func\s+NewStore\([^)]*\)\s+\*?[a-z]\w*'
    message: "NewStore should return an exported concrete type, so callers can read its documentation and use every method."
hints:
  - "Rename memStore to Store, change its map to map[string]User, and give Put and Get User in place of any."
  - "NewStore then returns *Store. Greeting needs only Get: declare `type userGetter interface { Get(id string) (User, error) }` beside it."
  - "With Get returning a User, the type switch has nothing to do. IDs can use slices.Sorted(maps.Keys(...))."
```

## Senior signals

- You choose receivers by the rules (mutation, locks, size, consistency) and can say why a value receiver silently drops writes and why a copied mutex is no lock.
- You read "method has pointer receiver" as a statement about addressability: an interface holds a copy nobody can address.
- You declare interfaces in the package that uses them, small and usually unexported, and introduce them when a second implementation or a test needs them, not before.
- You return concrete types by default and can name the exceptions: `error`, implementations chosen at run time, deliberate encapsulation, the interface as product.
- You never let a concrete error pointer reach an `error` result, and you recognise `<nil>` in a log as the nil-interface trap.
- You treat a type switch over concrete types as a missing method and `any` in a signature as a missing type.
- You know an interface call costs about the same as a non-inlined direct call, a nanosecond more than an inlined one here, and that it almost never decides a design.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    type Counter struct{ n int }

    func (c Counter) Inc() { c.n++ }

    func main() {
    	var c Counter
    	c.Inc()
    	c.Inc()
    	fmt.Println(c.n)
    }
    ```
  options: ["It does not compile: Inc must have a pointer receiver", "`1`", "`2`", "`0`"]
  answer: 3
  explanation: >-
    A value receiver is a copy of c, so each Inc increments its own copy and throws it away; c.n stays 0. It compiles, because changing a copy is legal; staticcheck's SA4005 reports the ineffective assignment. A pointer receiver, func (c *Counter) Inc(), makes c.Inc() mean (&c).Inc() and prints 2.
- q: |-
    What happens when you build this?

    ```go fails
    package main

    import "fmt"

    type Celsius float64

    func (c *Celsius) String() string { return fmt.Sprintf("%.1f°C", float64(*c)) }

    func main() {
    	var s fmt.Stringer = Celsius(21)
    	fmt.Println(s)
    }
    ```
  options: ["It prints `21`, because Println ignores the pointer method", "It panics: nil pointer dereference in String", "It fails: Celsius does not implement fmt.Stringer", "It prints `21.0°C`"]
  answer: 2
  explanation: >-
    String has a pointer receiver, so it is in the method set of *Celsius but not of Celsius. The interface would hold a copy of the value that nothing can address, so the compiler refuses: "Celsius does not implement fmt.Stringer (method String has pointer receiver)". Storing a pointer works, or, for a small immutable type like this one, a value receiver is the better fix.
- q: |-
    What does this print?

    ```go
    func check(name string) *ValidationError {
    	if name == "" {
    		return &ValidationError{Field: "name"}
    	}
    	return nil
    }

    func register(name string) error {
    	return check(name)
    }

    func main() {
    	err := register("ana")
    	fmt.Println(err == nil, err)
    }
    ```
  options: ["It panics: nil pointer dereference in Error", "`false name is invalid`", "`true <nil>`", "`false <nil>`"]
  answer: 3
  explanation: >-
    check returns a nil *ValidationError, and returning it as error makes an interface whose type is *ValidationError and whose value is a nil pointer. An interface is nil only when both are absent, so err == nil is false, and printing it shows <nil> (Error panics on the nil pointer, and fmt recovers and prints a nil receiver as <nil>). The fix is for check to return error, with the literal nil on success.
- q: |-
    `ProfileHandler` only ever calls `ByID`. Which change would a reviewer ask for?

    ```go
    // UserRepository is declared beside its only implementation.
    type UserRepository interface {
    	ByID(id string) (User, error)
    	ByEmail(email string) (User, error)
    	Create(u User) error
    	Update(u User) error
    	Delete(id string) error
    }

    type postgresRepo struct{ db *sql.DB }

    func NewPostgresRepo(db *sql.DB) UserRepository { return &postgresRepo{db: db} }
    ```
  options: ["Add a compile-time assertion that postgresRepo satisfies it", "Return an exported concrete repo; the handler declares a ByID interface", "Generate a mock of UserRepository so the handler's tests can use it", "Rename the interface to IUserRepository to mark it as abstract"]
  answer: 1
  explanation: >-
    Interfaces belong to the package that uses them and should hold only the methods it calls (Go Code Review Comments, "Interfaces"), and constructors return concrete types so callers get the full API and the type can grow without breaking anyone. A generated mock keeps the five-method coupling, a prefix changes nothing, and the assertion is redundant because the constructor already converts the type.
- q: >-
    Calling a one-line method 1,000 times, measured on Go 1.27: how did a call through an interface compare?
  options: ["About 5 times slower than a non-inlined direct call", "About the same as a non-inlined call; inlining was the gap", "Slower than any direct call, by about 100 ns", "Faster than a call through a generic function, which boxes"]
  answer: 1
  explanation: >-
    Through an interface took 1.36 to 1.48 ns per call, a direct call with inlining forbidden 1.58 to 1.66 ns, and an inlined direct call 0.31 ns. The indirect call itself is cheap and well predicted; what the interface costs is the inlining the compiler cannot do across it. A generic function over pointer types was no faster (1.45 to 1.64 ns), because all pointer types share one compiled shape.
```
