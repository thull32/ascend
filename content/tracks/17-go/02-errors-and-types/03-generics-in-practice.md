---
slug: generics-in-practice
title: "Generics in practice: type parameters where they pay, interfaces where they don't"
description: Read any generic signature, tell when a type parameter earns its place and when an interface is the better tool, replace a decade of hand-written helpers with slices, maps and cmp, write iterators with iter.Seq, and know what Go's generics cost at run time, measured.
minutes: 55
difficulty: medium
tags: [go, golang, generics, type-parameters, constraints, slices, maps, cmp, iterators, iter, languages]
---
A Python reporting module that has worked for years:

```python
from typing import Protocol, TypeVar


class Notifier(Protocol):
    def notify(self, msg: str) -> None: ...


N = TypeVar("N", bound=Notifier)


def announce(notifier: N, order: Order) -> None:
    notifier.notify(f"order {order.id}: {order.total / 100:.2f}")


def regions(orders: list[Order]) -> list[str]:
    return sorted({o.region for o in orders})


def largest_first(orders: list[Order]) -> None:
    orders.sort(key=lambda o: o.total, reverse=True)


def flagged(order: Order, ids: list[int]) -> bool:
    return order.id in ids
```

In Python, `in` works on any list and `sort` takes any key, because nothing is checked until the line runs; the `TypeVar` is a note for mypy that the interpreter ignores. Go had no equivalent for its first decade: type parameters arrived in Go 1.18 (March 2022) and a generic standard library in 1.21. A Python engineer porting this module in their first month writes what that decade's Stack Overflow answers say, and then, having found the new feature, translates the `TypeVar` as well:

```go
func containsString(xs []string, s string) bool {
	for _, x := range xs {
		if x == s {
			return true
		}
	}
	return false
}

func containsInt64(xs []int64, n int64) bool {
	for _, x := range xs {
		if x == n {
			return true
		}
	}
	return false
}

// Regions returns the distinct regions, sorted.
func Regions(orders []Order) []string {
	var out []string
	for _, o := range orders {
		if !containsString(out, o.Region) {
			out = append(out, o.Region)
		}
	}
	sort.Strings(out)
	return out
}

// LargestFirst sorts orders by total, largest first.
func LargestFirst(orders []Order) {
	sort.Slice(orders, func(i, j int) bool { return orders[i].Total > orders[j].Total })
}

// Flagged reports whether the fraud team has flagged the order.
func Flagged(o Order, flagged []int64) bool {
	return containsInt64(flagged, o.ID)
}

// Announce tells a customer about their order, through any notifier.
func Announce[N Notifier](n N, o Order) error {
	return n.Notify(fmt.Sprintf("order %d: %d.%02d", o.ID, o.Total/100, o.Total%100))
}
```

It compiles, `go vet` is quiet and the tests pass. The review has four comments:

1. **`containsString` and `containsInt64` are one function, and it is in the standard library.** `slices.Contains` (Go 1.21) works on a slice of any comparable type. Two copies today become five by next year, each with its own tests or none.
2. **`Regions` hand-rolls a set.** It scans `out` for every order, and then sorts with the pre-generics `sort` package. `slices.Sort` followed by `slices.Compact` says "sorted, distinct" in two calls.
3. **`sort.Slice` takes `any`.** It swaps elements through reflection and indexes the slice through a closure that refers back to it. `slices.SortFunc` with `cmp.Compare` is type-checked and, on 100,000 orders sorted by total, took **8.2 ms** with no allocations against **11.8 ms** and three allocations for `sort.Slice` (Go 1.27.1, a 32-thread Ryzen 9 9950X3D under WSL2, `GOMAXPROCS=1`, three runs within 1% of each other). The `sort.Slice` documentation now says as much: in many situations `slices.SortFunc` "is more ergonomic and runs faster". The comparison also has no tie-break, so two orders with the same total come out in either order.
4. **`Announce[N Notifier]` is a type parameter used only to call a method.** That is what an interface is for: `func Announce(n Notifier, o Order) error`.

The same module as a Go reviewer would write it:

```go
// Regions returns the distinct regions, sorted.
func Regions(orders []Order) []string {
	regions := make([]string, 0, len(orders))
	for _, o := range orders {
		regions = append(regions, o.Region)
	}
	slices.Sort(regions)
	return slices.Compact(regions)
}

// LargestFirst sorts orders by total, largest first; equal totals by ID.
func LargestFirst(orders []Order) {
	slices.SortFunc(orders, func(a, b Order) int {
		return cmp.Or(cmp.Compare(b.Total, a.Total), cmp.Compare(a.ID, b.ID))
	})
}

// Flagged reports whether the fraud team has flagged the order.
func Flagged(o Order, flagged []int64) bool {
	return slices.Contains(flagged, o.ID)
}

// Announce tells a customer about their order, through any notifier.
func Announce(n Notifier, o Order) error {
	return n.Notify(fmt.Sprintf("order %d: %d.%02d", o.ID, o.Total/100, o.Total%100))
}
```

Three comments replaced code with the standard library's, and one removed a type parameter. That is the shape of this lesson: in Go you mostly *use* generics, the standard library's, and when you write one the question is whether its type parameter earns its place. The mechanics come first, because you cannot judge a signature you cannot read.

## Reading a generic signature

Here is a function you will meet constantly, as `go doc` prints it:

```text
func Sort[S ~[]E, E cmp.Ordered](x S)
```

The square brackets declare type parameters, each with a **constraint**. A constraint is an interface, and since Go 1.18 an interface describes a *type set*: the types it permits. Method elements restrict the set to types that have those methods, as they always did. Type elements are new and are only allowed in constraints:

- a **union**, `int | int64 | float64`, permits exactly those types;
- a **tilde**, `~int64`, permits every type whose underlying type is `int64`, so a `type Cents int64` is in the set and a plain `int64` union would reject it;
- **`any`** is `interface{}`, every type; it permits nothing you cannot do with every type, so not even `==`;
- **`comparable`** is every type that supports `==` and `!=`, the set map keys come from;
- **`cmp.Ordered`** is a union of `~int`, `~int8` through `~uint64`, `~uintptr`, `~float32`, `~float64` and `~string`: the types with `<`.

So `Sort` reads: for any slice type `S` whose underlying type is `[]E`, where `E` can be compared with `<`. The two most common mistakes with these rules both fail at compile time. Using `==` under `any`:

```go fails
package main

import "fmt"

// Contains reports whether v is in xs.
func Contains[T any](xs []T, v T) bool {
	for _, x := range xs {
		if x == v {
			return true
		}
	}
	return false
}

func main() {
	fmt.Println(Contains([]string{"eu", "us"}, "us"))
}
```

```text
./contains_any.fails.go:8:6: invalid operation: x == v (incomparable types in type set)
```

The type set of `any` includes slices, maps and functions, which have no `==`; the constraint must be `comparable`. Leaving out the tilde:

```go fails
package main

import "fmt"

type Number interface {
	int | int64 | float64
}

func Sum[T Number](xs []T) T {
	var total T
	for _, x := range xs {
		total += x
	}
	return total
}

type Cents int64

func main() {
	fmt.Println(Sum([]Cents{1999, 500}))
}
```

```text
./sum_tilde.fails.go:20:17: Cents does not satisfy Number (possibly missing ~ for int64 in Number)
```

Domain types are usually defined types (`Cents`, `UserID`, `time.Duration`), so a numeric constraint without `~` rejects exactly the values you most want to pass. With both fixed:

```go
// Number is satisfied by any type whose underlying type is one of these.
type Number interface {
	~int | ~int64 | ~float64
}

// Sum adds up xs. S is the caller's slice type, so a named slice type works too.
func Sum[S ~[]E, E Number](xs S) E {
	var total E
	for _, x := range xs {
		total += x
	}
	return total
}

type Cents int64

type Basket []Cents

func main() {
	fmt.Println(Sum(Basket{1999, 500}))       // S = Basket, E = Cents
	fmt.Println(Sum([]float64{0.25, 0.5}))    // S = []float64, E = float64
	fmt.Println(Sum[[]int]([]int{1, 2, 3}))   // S given, E inferred from it
	fmt.Println(Sum[[]int64, int64](nil) + 7) // both given
}
```

```text
2499
0.75
6
7
```

Trace the first call. The argument's type is `Basket`, so `S = Basket`. `S`'s constraint is `~[]E`, and `Basket`'s underlying type is `[]Cents`, so `E = Cents`. `Cents`'s underlying type `int64` is in `Number`'s type set, so the call is valid, and the compiler uses `Sum[Basket, Cents]`, which returns a `Cents`. Why `S ~[]E` and not simply `[]E`? For `Sum` it changes nothing, because a `Basket` is assignable to `[]Cents`. It matters for functions that *return* the slice: `slices.Compact(basket)` returns a `Basket`, with its methods, rather than a bare `[]Cents`.

One more rule: an interface with type elements is a constraint and nothing else. `var n Number` does not compile ("cannot use type Number outside a type constraint: interface contains type constraints"), so a union cannot stand in for a sum type; the next lesson takes up what Go offers instead.

## Inference, instantiation, and where inference stops

Calling a generic function **instantiates** it: the type arguments are substituted and the result is an ordinary function. You rarely write the type arguments because the compiler infers them from the arguments' types, as in the trace above, and partial lists are allowed: `Sum[[]int](...)` gives `S` and lets the compiler work out `E`. In a call, inference works from the arguments; it never looks at the variable the result is assigned to:

```go fails
package main

import (
	"encoding/json"
	"fmt"
)

type Config struct {
	Port int `json:"port"`
}

// Decode parses data as JSON into a new T.
func Decode[T any](data []byte) (T, error) {
	var v T
	err := json.Unmarshal(data, &v)
	return v, err
}

func main() {
	cfg, err := Decode([]byte(`{"port": 8080}`))
	fmt.Println(cfg, err)
}
```

```text
./decode_infer.fails.go:20:20: in call to Decode, cannot infer T (declared at ./decode_infer.fails.go:13:13)
```

`Decode[Config](data)` compiles. A function whose type parameter appears only in its results always needs it written at the call; that is often a sign the parameter belongs to the caller's variable instead (`json.Unmarshal(data, &cfg)` needs no type argument).

## Generic types, and methods since Go 1.27

A type can have type parameters too, and its methods use them through the receiver:

```go
// Set is an unordered collection of distinct values. The zero Set is not
// usable; make one with NewSet.
type Set[T comparable] struct {
	m map[T]struct{}
}

func NewSet[T comparable](vs ...T) Set[T] {
	s := Set[T]{m: make(map[T]struct{}, len(vs))}
	for _, v := range vs {
		s.Add(v)
	}
	return s
}

func (s Set[T]) Add(v T)          { s.m[v] = struct{}{} }
func (s Set[T]) Has(v T) bool     { _, ok := s.m[v]; return ok }
func (s Set[T]) Len() int         { return len(s.m) }
func (s Set[T]) All() iter.Seq[T] { return maps.Keys(s.m) }
```

`Set[string]` is an instantiation, a type like any other. `All` follows the convention the `iter` package documents: a collection's iterator method is called `All`. Until Go 1.27 a method could use its receiver's type parameters but not declare its own, so an operation that changes the element type had to be a function:

```go
// MapSet applies f to every element: before Go 1.27 a function, because a
// method could not have type parameters of its own.
func MapSet[T, U comparable](s Set[T], f func(T) U) Set[U] {
	out := NewSet[U]()
	for v := range s.All() {
		out.Add(f(v))
	}
	return out
}

// Map is the same operation as a generic method, legal since Go 1.27.
func (s Set[T]) Map[U comparable](f func(T) U) Set[U] {
	out := NewSet[U]()
	for v := range s.All() {
		out.Add(f(v))
	}
	return out
}
```

Go 1.27 lifted that restriction; the release notes call generic methods a "widely anticipated change", and the same release gave `math/rand/v2`'s `Rand` a generic method `N` to match its generic function. The method form needs a module that says `go 1.27` or later; in one that says `go 1.26`:

```text
./set.go:41:21: generic method requires go1.27 or later (-lang was set to go1.26; check go.mod)
```

And one restriction stays: interface methods cannot have type parameters, and a generic method cannot implement an ordinary interface method.

```go fails
package main

import "fmt"

type Celsius float64

type Thermometer struct{ c Celsius }

// Read converts the reading to whatever float type the caller wants.
func (t Thermometer) Read[F ~float64]() F { return F(t.c) }

type Reader interface {
	Read() float64
}

func main() {
	var r Reader = Thermometer{21.5}
	fmt.Println(r.Read())
}
```

```text
./generic_method_iface.fails.go:17:17: cannot use Thermometer{…} (value of struct type Thermometer) as Reader value in variable declaration: Thermometer does not implement Reader (wrong type for method Read)
		have Read[F ~float64]() F
		want Read() float64
```

Generic methods are namespacing, not polymorphism: `s.Map(f)` reads better than `MapSet(s, f)`, and that is all it buys. Keep the function form in a library whose `go.mod` must stay below 1.27, and in any API where a caller might want to reach the operation through an interface.

## When a type parameter earns its place

Ian Lance Taylor's Go blog post ["When To Use Generics"](https://go.dev/blog/when-generics) (2022) is the reference, and it opens with the rule this course quotes most: "write Go programs by writing code, not by defining types". Its cases where type parameters help:

- **Functions over the language's container types**, slices, maps and channels, that assume nothing about the element type. `slices.Contains` and `maps.Keys` are the archetype.
- **General-purpose data structures** that the language does not have: a set, a tree, an ordered map. Storing `T` directly, rather than `any`, keeps values unboxed and removes the type assertions on the way out.
- **A method whose implementation is the same for every type**, such as `Len` and `Swap` for any slice.

And its cases where they do not:

- **When all you do is call a method on the value**, use an interface. Its example is `func ReadSome[T io.Reader](r T)`, which should stay `func ReadSome(r io.Reader)`; it adds that a type parameter will generally not be faster than an interface, so do not switch for speed. `Announce[N Notifier]` is this case.
- **When the implementation differs per type**, use an interface and write the methods. Reading from a file and from a random number generator share a signature, not code.
- **When the operation must work on types without methods and differs per type**, use reflection, as `encoding/json` does.

Its closing guideline: if you find yourself writing the exact same code several times, differing only in the types, consider a type parameter; until then, avoid them. The post's own wording is to avoid type parameters "until you notice that you are about to write the exact same code multiple times".

Google's Go style decisions, "Generics", agree and go further. Generics are "allowed where they fulfill your business requirements", but be wary of premature use; do not use them "just because you are implementing an algorithm or data structure that does not care about the type of its member elements"; if only one type is instantiated in practice, write the code for that type, because adding polymorphism later is easier than removing abstraction that turned out to be unnecessary. They warn against generic domain-specific languages, error-handling frameworks and assertion libraries, repeat "Write code, don't design types" (from a GopherCon talk by Robert Griesemer and Ian Lance Taylor), and add the inverse case: instead of `any` with excessive type switching, consider generics.

The two sources differ on data structures: Taylor lists them as a good use, Google says not merely because the element type does not matter. They agree on the test that settles it, a second real instantiation. This course's rule: write it for the concrete type; add the type parameter when the second type arrives with the same code; write a general container generically from the start only when it lives in a shared package whose purpose is to be reused.

| You are writing | Reach for | Because |
|---|---|---|
| Code that calls the value's methods | An interface parameter | The method set is the contract; nothing about the type is needed |
| Per-type behaviour behind one name | An interface with methods per type | The implementations differ |
| The same code over slices, maps or channels of different element types | A type parameter, or the `slices`/`maps` function that already exists | The code is identical; only the type changes |
| A container or algorithm used with one type | The concrete type | One instantiation is not a pattern yet |
| Per-type behaviour for types with no methods | Reflection | Neither interfaces nor type parameters apply |
| `any` plus a type switch over a closed list | An interface, separate functions, or a type parameter if the cases share code | The switch is a hand-written dispatch table |

## The standard library that replaced the helpers

Most of what generics changed in day-to-day Go is in three packages and three builtins. Before 1.21, every codebase had its own `contains`, `keys` and `min`; the experimental `golang.org/x/exp/slices` and `maps` packages carried the designs from 1.18 until they were promoted.

| You need | Pre-generics shape | Now | Since |
|---|---|---|---|
| Membership, position | a loop per element type | `slices.Contains`, `Index`, `IndexFunc` | 1.21 |
| Sorting | `sort.Slice`, `sort.Sort` with three methods | `slices.Sort`, `SortFunc`, `SortStableFunc` | 1.21 |
| Search a sorted slice | `sort.Search` with a closure | `slices.BinarySearch`, returning index and found | 1.21 |
| Distinct values of a sorted slice | a loop | `slices.Compact` | 1.21 |
| Copy, insert, delete | `append` idioms | `slices.Clone`, `Insert`, `Delete` | 1.21 |
| A map's keys in order | loop, append, sort | `slices.Sorted(maps.Keys(m))` | 1.23 |
| Copy a map | a loop | `maps.Clone` | 1.21 |
| Three-way compare; first non-zero value | `if` chains | `cmp.Compare` (1.21); `cmp.Or` (1.22) | |
| Smallest, largest, empty a map | `math.Min` (float64 only), loops | `min`, `max`, `clear` builtins | 1.21 |
| Compute once, on first use | `sync.Once` plus a variable | `sync.OnceValue`, `OnceValues` | 1.21 |
| Swap a pointer atomically | `atomic.Value` plus a type assertion | `atomic.Pointer[T]` | 1.19 |

A tour, with its output:

```go
	stock := map[string]int{"pear": 3, "apple": 7, "fig": 0}
	for _, name := range slices.Sorted(maps.Keys(stock)) { // a stable order, every run
		fmt.Print(name, "=", stock[name], " ")
	}
	fmt.Println()

	tiers := []int{100, 500, 1000}
	i, found := slices.BinarySearch(tiers, 250) // where 250 would go
	tiers = slices.Insert(tiers, i, 250)
	fmt.Println(i, found, tiers)

	tags := []string{"sale", "new", "sale", "eu", "new"}
	slices.Sort(tags)
	tags = slices.Compact(tags) // drops adjacent duplicates
	fmt.Println(tags, min(3, 1, 2), max(0.5, 2.5))

	orders := []Order{{"us", 900}, {"eu", 400}, {"us", 1200}, {"eu", 400}}
	slices.SortFunc(orders, func(a, b Order) int {
		return cmp.Or(
			cmp.Compare(a.Region, b.Region), // region ascending, then
			cmp.Compare(b.Total, a.Total),   // total descending
		)
	})
	fmt.Println(orders)

	var flagPort, envPort int               // neither was set
	port := cmp.Or(flagPort, envPort, 8080) // the first that is not the zero value
	load := sync.OnceValue(func() Config {
		fmt.Println("loading config once")
		return Config{Port: port, Timeout: 30}
	})
	var current atomic.Pointer[Config] // no interface{} and no type assertion on Load
	cfg := load()
	current.Store(&cfg)
	fmt.Println(current.Load().Port, load().Timeout)

	clear(stock)
	fmt.Println(len(stock))
```

```text
apple=7 fig=0 pear=3 
1 false [100 250 500 1000]
[eu new sale] 1 2.5
[{eu 400} {eu 400} {us 1200} {us 900}]
loading config once
8080 30
0
```

Three details from that run. `maps.Keys` returns an iterator, not a slice: the experimental package's `Keys` returned `[]K`, the standard library left `Keys` out of 1.21 and added it in 1.23 as an `iter.Seq`, so `slices.Sorted(maps.Keys(m))` is the idiom for "the keys, in order", and map iteration order stays random everywhere else. `cmp.Or` chains comparisons into a multi-key sort, but it is an ordinary function: every argument is evaluated before it runs, so `cmp.Or(cached, expensiveLookup())` always pays for the lookup. And `slices.Compact`, `Delete`, `DeleteFunc`, `CompactFunc` and `Replace` changed in Go 1.22: they now zero the elements between the new length and the old (the failure modes below show what that breaks). Lesson 1 of this module adds one more generic function to the list, `errors.AsType` (Go 1.26).

Some of this is mechanical. Since Go 1.26 `go fix` runs modernizers, and on the opening's file it rewrote both `contains` helpers:

```text
$ go fix -diff .
@@ -17,21 +18,11 @@
 }
 
 func containsString(xs []string, s string) bool {
-	for _, x := range xs {
-		if x == s {
-			return true
-		}
-	}
-	return false
+	return slices.Contains(xs, s)
 }
```

(Trimmed: the file headers, the hunk adding the `slices` import, and the same change to `containsInt64`.) It left the one-line helpers in place for a person to inline, and left `sort.Slice` alone: its `slicessort` fixer handles only slices of basic types sorted with `<`. The judgement, which helpers to delete and which comparison to write, stays with the reviewer.

## Iterators: range over a function

Go 1.23 made `range` accept a function. The `iter` package names the two shapes, `iter.Seq[V]`, a `func(yield func(V) bool)`, and `iter.Seq2[K, V]`, a `func(yield func(K, V) bool)`. Taylor's ["Range Over Function Types"](https://go.dev/blog/range-functions) (2024) gives the reason: every container had its own way to be walked (a callback here, a `Next` method there), so no function could work on all of them.

The mechanism is a rewrite. For `for x := range seq { body }`, the compiler turns `body` into a function and calls `seq` with it as `yield`. Each call to `yield` runs the loop body once; `yield` returns `true` to ask for more, and `false` when the body executed `break` or `return`, after which the iterator must stop calling it. Everything stays on one goroutine: no channel, no scheduler. Here is a paginated API exposed as an iterator, which fetches a page only when the loop reaches it:

```go
// Items yields every item of every page. It fetches a page only when the loop
// asks for that page's first item, and stops fetching as soon as the loop
// stops. A failed fetch is yielded once, as the error, and ends the sequence.
func Items(fetch func(cursor string) (Page, error)) iter.Seq2[string, error] {
	return func(yield func(string, error) bool) {
		cursor := ""
		for {
			page, err := fetch(cursor)
			if err != nil {
				yield("", err)
				return
			}
			for _, item := range page.Items {
				if !yield(item, nil) {
					return
				}
			}
			if page.Next == "" {
				return
			}
			cursor = page.Next
		}
	}
}
```

```go
	var fetches int
	for item, err := range Items(fakeAPI(&fetches)) {
		if err != nil {
			fmt.Println("error:", err)
			break
		}
		if item == "inv-3" {
			fmt.Println("found", item)
			break
		}
	}
	fmt.Println("fetches:", fetches)
```

```text
found inv-3
fetches: 2
```

Trace it, with pages `[inv-1 inv-2]`, `[inv-3 inv-4]`, `[inv-5]`:

| Step | Iterator | Loop body | Fetches |
|---|---|---|---|
| 1 | `fetch("")` returns page 1; `yield("inv-1", nil)` | not `inv-3`; returns, so `yield` returns `true` | 1 |
| 2 | `yield("inv-2", nil)` | same | 1 |
| 3 | `page.Next` is `"p2"`; `fetch("p2")`; `yield("inv-3", nil)` | prints, `break`: `yield` returns `false` | 2 |
| 4 | `!yield(...)` is true: `return` | the loop ends; `main` continues | 2 |

Page 3 is never fetched. The same function driven to the end, against a fake API whose fourth fetch fails, prints `error after 5 items: 503 from the invoices API` and `fetches: 4`. That is the convention for fallible sequences: `iter.Seq2[T, error]`, an error yielded once and ending the sequence, documented on the function. The alternative, a `bufio.Scanner`-style type with an `Err` method checked after the loop, keeps the loop variable single, at the price of a check that callers forget.

Iterators compose with the generic functions: `slices.Collect(seq)` gathers one into a slice, `slices.Sorted(seq)` gathers and sorts, `slices.Values(s)` and `slices.All(s)` turn a slice into one, `maps.Collect` builds a map from a `Seq2`. When a `range` loop cannot drive the iteration, because two sequences must advance in step, `iter.Pull` turns a push iterator into a `next` function:

```go
// Merge yields the values of two sorted sequences in sorted order. A range
// loop can drive only one push iterator, so Merge turns both into pull
// iterators and decides which one to advance.
func Merge(a, b iter.Seq[int]) iter.Seq[int] {
	return func(yield func(int) bool) {
		nextA, stopA := iter.Pull(a)
		defer stopA()
		nextB, stopB := iter.Pull(b)
		defer stopB()

		va, okA := nextA()
		vb, okB := nextB()
		for okA || okB {
			if okA && (!okB || va <= vb) {
				if !yield(va) {
					return
				}
				va, okA = nextA()
			} else {
				if !yield(vb) {
					return
				}
				vb, okB = nextB()
			}
		}
	}
}
```

```text
[1 2 3 4 9 10 11]
```

`stop` must be called if you abandon the sequence before `next` reports the end; `defer stop()` is the documented habit.

### Slice, iterator, channel or `Pull`: what each costs

Producing the squares of 0 to 99,999 and summing them, four ways (`GOMAXPROCS=1`, two runs, identical to two significant figures):

| Producer | ns per value | Allocated per run |
|---|---|---|
| Return a `[]int` | 0.60 | 802,816 B |
| `iter.Seq[int]` | 1.0 | 0 B |
| `iter.Pull` over the same `Seq` | 44 | 226 B |
| Goroutine sending on an unbuffered channel | 100 | 136 B |

With all 32 threads available, the slice rose to 1.8 to 1.9 ns per value, while the iterator stayed at 1.0 and the channel at 92 to 94. Read the table as three decisions:

- **An iterator beats a slice** when the caller may stop early, the sequence is large or unbounded, or producing a value has a cost the caller should only pay on demand (the page fetches above). A slice beats an iterator when the caller needs `len`, indexing or several passes, or the data is already in memory.
- **An iterator beats a channel** for sequential iteration, by two orders of magnitude, and it cannot leak: the generator-goroutine pattern from Python's `yield` leaves its goroutine blocked on a send whenever the loop breaks early, which [goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes) takes apart. A channel is for handing values between goroutines that run concurrently, not for looping.
- **`iter.Pull` is for lockstep**, as in `Merge`, not for ordinary loops: it costs 40 times a plain iterator because it runs the sequence as a coroutine with a switch per value.

### Where the community still argues

The Go team's case is Taylor's post and, behind the design, Russ Cox's essay ["Storing Data in Control Flow"](https://research.swtch.com/pcdata) (2023): state kept in the call stack, a recursive walk that calls `yield`, is easier to read than the same state kept in an explicit iterator struct. The dissent is that the rewrite hides control flow. Ginger Bill, the creator of the Odin language, wrote the best-known version, ["Why People are Angry over Go 1.23 Iterators"](https://www.gingerbill.org/article/2024/06/17/go-iterator-design/) (2024): the design makes Go "feel too functional rather than being an unabashed imperative language", and he would not have allowed custom iterators at all.

In practice teams have settled between the two. Iterators are accepted for walking your own containers (`All`), for lazy and paginated sources, and in the standard library's new APIs (`strings.Lines`, `strings.SplitSeq`, `maps.Keys`). Chains of `Filter` and `Map` adapters that turn a three-line `for` loop into nested closures are what reviewers push back on. This course's position matches: return an `iter.Seq` where you would otherwise return a channel or build a slice only to range over it; write the loop body as a loop.

## What generics cost

Go compiles generics with **GC shape stenciling and dictionaries**, described in the design document ["Go 1.18 Implementation of Generics via Dictionaries and Gcshape Stenciling"](https://github.com/golang/proposal/blob/master/design/generics-implementation-dictionaries-go1.18.md). The compiler generates one copy of a generic function per *GC shape*: two type arguments share a shape when they have the same underlying type, and every pointer type shares one shape. Each call passes a hidden dictionary, built at compile time for the concrete type arguments, holding their type descriptors, the derived types, and the itabs needed to call methods or convert to interfaces. Operators and builtins on a shape compile to direct code, since an `int` shape knows how to add; a method call on a type parameter is made through the dictionary, as an indirect call. The binary from the measurement below shows it:

```text
$ go tool nm generic_cost | grep -E 'main\.(total\[|\.dict)'
  4d2d20 R main..dict.total[*main.PItem]
  4d2d00 R main..dict.total[main.Item]
  4c5e40 T main.total[go.shape.*uint8]
  4c5f00 T main.total[go.shape.struct { main.cents int; main.qty int }]
```

One function body for the struct shape, one for all pointer types (named after `*uint8`), and a dictionary per concrete type argument. Rust, by contrast, generates a separate copy for every type (monomorphisation), and Java erases the type to `Object`; Go sits between, trading some speed for smaller binaries and faster builds.

The cost follows from that, measured on 10,000 elements with `testing.Benchmark` (functions marked `//go:noinline`, `GOMAXPROCS=1`, three runs within a few percent):

| Code | Version | ns per element |
|---|---|---|
| Sum `Price()` over items | concrete, `[]Item` (the method inlines) | 0.25 |
| | generic `total[T Pricer]`, `T = Item` | 0.77 |
| | generic `total[T Pricer]`, `T = *PItem` | 0.85 |
| | interface, `[]Pricer` | 0.81 |
| Membership test, value absent | concrete `containsInt` | 0.18 |
| | generic `slices.Contains[int]` | 0.18 |
| | `[]any` with `==` | 1.70 |

Allowing inlining changed nothing that matters: the generic versions stayed at 0.88 to 0.94 against 0.25 for the concrete loop. The rule falls out of the mechanism. **A type parameter used through operators and builtins costs nothing**: `slices.Contains` runs exactly as fast as the hand-written loop, and ten times faster than the `[]any` version it replaced. **A type parameter used through methods costs what an interface costs**, about three times the concrete loop here, because the method cannot be inlined through the dictionary. Taylor's post says the same without numbers: a type parameter will generally not be faster than an interface. Generics are a tool for writing code once, not a performance tool.

## The generics timeline, 1.18 to 1.27

| Release | Change |
|---|---|
| 1.18 | Type parameters, constraints with `~` and unions, `any`, `comparable` |
| 1.19 | `atomic.Pointer[T]` and the other typed atomics |
| 1.20 | Ordinary interfaces satisfy `comparable` (an `==` on an incomparable dynamic type panics at run time) |
| 1.21 | `slices`, `maps`, `cmp`; `min`, `max`, `clear`; `sync.OnceValue`; inference of generic functions passed as arguments |
| 1.22 | `cmp.Or`; `slices.Delete` and friends zero the vacated tail; `slices.Concat` |
| 1.23 | Range over functions, `iter`, iterator functions in `slices` and `maps` |
| 1.24 | Generic type aliases: `type Set[T comparable] = map[T]struct{}` |
| 1.25 | No language change; the specification dropped the notion of "core types" |
| 1.26 | A generic type may refer to itself in its own type parameter list; `errors.AsType` |
| 1.27 | Generic methods; function type inference in every assignment context |

## When to break the rule

- **A hot path with a method constraint.** If a profile shows a generic function calling methods through its constraint, write the concrete version for the hot type; the table above is the 3x you get back.
- **A slice of concrete values passed to code that only calls methods.** `func NotifyAll(ns []Notifier)` cannot accept a `[]*EmailNotifier`; the caller must copy each element into a new `[]Notifier`. `func NotifyAll[N Notifier](ns []N)` accepts it as is. When callers hold large concrete slices, that is a real reason for the type parameter.
- **An exported generic API.** It is a promise you keep forever, and callers read its constraints in every error message. Google's guide asks for documentation and runnable examples; this course adds: wait for the second caller.
- **Code that must build with an older toolchain.** A library whose `go.mod` says `go 1.22` cannot range over functions or declare generic methods; keep slices and functions there.

## How it fails in production

**A nil pointer panic after upgrading to Go 1.22, in code that did not change.** Symptom: a crash in a request handler, on a line that reads an element of a slice of pointers. Diagnosis: the code removed an element with `slices.Delete` and kept using the *old* slice header, whose last slots now hold `nil`:

```go
	all := []*Session{{"ana"}, {"bo"}, {"cy"}}
	active := slices.Delete(all, 0, 1) // drop ana's session

	fmt.Println(len(active), active[0].User, active[1].User)
	fmt.Println(all[2] == nil) // the vacated slot was zeroed
	fmt.Println(all[2].User)   // code still holding the old slice
```

```text
2 bo cy
true
panic: runtime error: invalid memory address or nil pointer dereference
[signal SIGSEGV: segmentation violation code=0x1 addr=0x0 pc=0x499fb4]
```

(Trimmed after the signal line: the goroutine trace names `delete_zeroing.go:16`.) 
Before 1.22 the old header still saw a stale `cy` there, a bug that hid as a duplicate and kept the dropped session reachable by the garbage collector; the zeroing fixed the leak and exposed the aliasing. Fix: use only the slice `Delete` returns, and `slices.Clone` first when anyone else holds the original.

**A panic from an iterator, only when a loop breaks early.** Symptom: `range function continued iteration after function for loop body returned false`, with the iterator's function in the stack. Diagnosis: the iterator ignores what `yield` returns:

```go
// retries yields attempt numbers 1, 2, 3 and ignores what yield returns.
func retries(yield func(int) bool) {
	for attempt := 1; attempt <= 3; attempt++ {
		yield(attempt)
	}
}

func main() {
	for attempt := range retries {
		fmt.Println("attempt", attempt)
		if attempt == 1 {
			break // the first attempt succeeded
		}
	}
}
```

```text
attempt 1
panic: runtime error: range function continued iteration after function for loop body returned false

goroutine 1 [running]:
main.main-range1(...)
	/…/yield_ignored.go:13
main.retries(...)
	/…/yield_ignored.go:8
```

(Trimmed: the last frame, `main.main`.) 
The runtime checks the contract because the loop body has already gone: running it again after a `break` would be undefined. Fix: `if !yield(v) { return }` at every call, and a test that breaks out of the loop early, which full-iteration tests never do.

**A second loop over the same data silently does nothing.** Symptom: a report's header row or a retry pass is empty; no error anywhere. Diagnosis: the iterator reads from a stream, so the first loop consumed it:

```go
// Lines yields the lines read from r. It is single-use: r is consumed by the
// first loop, and a second loop over the same Seq finds nothing.
func Lines(r io.Reader) iter.Seq[string] {
	sc := bufio.NewScanner(r)
	return func(yield func(string) bool) {
		for sc.Scan() {
			if !yield(sc.Text()) {
				return
			}
		}
	}
}

func main() {
	lines := Lines(strings.NewReader("id,total\n1,900\n2,400\n"))
	count := 0
	for range lines {
		count++
	}
	var header string
	for l := range lines {
		header = l
		break
	}
	fmt.Printf("%d lines, header %q\n", count, header)
}
```

```text
3 lines, header ""
```

The `iter` package documentation calls these single-use iterators and asks that their doc comments say so. Fix: document it; build a new iterator per loop (`Lines(r)` called where the loop is), or `slices.Collect` once if you need two passes.

**A generic helper made a hot loop three times slower.** Symptom: after a refactor that replaced per-type loops with one `func Total[T Pricer](xs []T) int`, a CPU profile shows the helper with an indirect call where `Price` used to be inlined. Diagnosis: the method goes through the dictionary, as measured above. Fix: keep the concrete loop on the hot type, or pass a `func(T) int` the compiler can see; benchmark before and after either way.

## What a reviewer flags

- **A type parameter only used to call methods** (`func F[T Iface](v T)`). Take the interface.
- **A constraint of `any` with a type switch inside.** The implementation differs per type, so it is an interface, or separate functions; the type parameter checks nothing.
- **A generic wrapper with one instantiation.** Write it for that type; generalise at the second.
- **`interface{}`-era code.** `sort.Slice` becomes `slices.SortFunc` with `cmp.Compare`; hand-rolled `contains`, `keys`, `min` and `max` go; `atomic.Value` plus an assertion becomes `atomic.Pointer[T]`; `sync.Once` plus a variable becomes `sync.OnceValue`.
- **A numeric constraint without `~`.** It rejects `Cents` and `time.Duration`.
- **A function returning a channel so the caller can range over it.** Return an `iter.Seq` (or `Seq2[T, error]`): no goroutine, nothing to leak, early `break` handled.
- **An iterator that ignores `yield`'s result,** or a single-use iterator whose doc comment does not say so.
- **The old slice used after `slices.Delete` or `Compact`.** Use the returned slice.
- **`cmp.Or` with an expensive argument.** Every argument runs; use an `if`.

## Exercises

```exercise
id: slices-not-helpers
title: "Make it idiomatic: let the standard library do it"
prompt: |
  This reporting package was written before Go had generics, and it shows:
  two copies of `contains`, two copies of an order-preserving
  deduplication, and `sort` with a reflection-based swap. Every test
  passes.

  Rewrite it the way a Go reviewer would in 2026:

  - use the `slices` and `cmp` packages instead of `sort` and the
    hand-written `contains` loops;
  - `Regions` (sorted and distinct) needs no helper at all;
  - `Customers` and `SKUs` both need "distinct, in first-seen order",
    which the standard library does not provide: write that once, as one
    function with a type parameter, instead of once per element type.

  The tests are in an external test package, so they see only the
  exported API; keep it as it is. Done when the tests still pass and the
  checks are quiet: no `sort` import, no `containsString`,
  `containsInt64`, `uniqueStrings` or `uniqueInt64s`, no loop that
  compares with `==` and returns `true` (that is `slices.Contains`), no
  helper that takes and returns a slice of one concrete type, and no map
  keyed by `string` or `int64` (a set written for one element type).
languages: [go]
starter:
  go: |
    package exercise

    import "sort"

    // Order is one order in the daily report.
    type Order struct {
    	ID       int64
    	Customer string
    	Region   string
    	Total    int     // cents
    	SKUs     []int64 // the products ordered
    	Tags     []string
    }

    func containsString(xs []string, s string) bool {
    	for _, x := range xs {
    		if x == s {
    			return true
    		}
    	}
    	return false
    }

    func containsInt64(xs []int64, n int64) bool {
    	for _, x := range xs {
    		if x == n {
    			return true
    		}
    	}
    	return false
    }

    // uniqueStrings returns xs without repeats, in first-seen order.
    func uniqueStrings(xs []string) []string {
    	seen := make(map[string]bool)
    	var out []string
    	for _, x := range xs {
    		if !seen[x] {
    			seen[x] = true
    			out = append(out, x)
    		}
    	}
    	return out
    }

    // uniqueInt64s returns xs without repeats, in first-seen order.
    func uniqueInt64s(xs []int64) []int64 {
    	seen := make(map[int64]bool)
    	var out []int64
    	for _, x := range xs {
    		if !seen[x] {
    			seen[x] = true
    			out = append(out, x)
    		}
    	}
    	return out
    }

    // Regions returns the distinct regions in the report, sorted.
    func Regions(orders []Order) []string {
    	var regions []string
    	for _, o := range orders {
    		regions = append(regions, o.Region)
    	}
    	regions = uniqueStrings(regions)
    	sort.Strings(regions)
    	return regions
    }

    // Customers returns each customer once, in the order of their first order.
    func Customers(orders []Order) []string {
    	var names []string
    	for _, o := range orders {
    		names = append(names, o.Customer)
    	}
    	return uniqueStrings(names)
    }

    // SKUs returns each product once, in the order it was first ordered.
    func SKUs(orders []Order) []int64 {
    	var skus []int64
    	for _, o := range orders {
    		skus = append(skus, o.SKUs...)
    	}
    	return uniqueInt64s(skus)
    }

    // HasTag reports whether the order carries the tag.
    func HasTag(o Order, tag string) bool {
    	return containsString(o.Tags, tag)
    }

    // Flagged returns the orders whose IDs the fraud team has flagged, in report order.
    func Flagged(orders []Order, flagged []int64) []Order {
    	var out []Order
    	for _, o := range orders {
    		if containsInt64(flagged, o.ID) {
    			out = append(out, o)
    		}
    	}
    	return out
    }

    // LargestFirst returns a copy of the orders sorted by total, largest first;
    // orders with equal totals are sorted by ID.
    func LargestFirst(orders []Order) []Order {
    	out := make([]Order, len(orders))
    	copy(out, orders)
    	sort.Slice(out, func(i, j int) bool {
    		if out[i].Total != out[j].Total {
    			return out[i].Total > out[j].Total
    		}
    		return out[i].ID < out[j].ID
    	})
    	return out
    }
test_file:
  go: |
    package exercise_test

    import (
    	"slices"
    	"testing"

    	"exercise"
    )

    func report() []exercise.Order {
    	return []exercise.Order{
    		{ID: 7, Customer: "ana", Region: "eu", Total: 1200, SKUs: []int64{30, 10}, Tags: []string{"gift"}},
    		{ID: 3, Customer: "bo", Region: "us", Total: 450, SKUs: []int64{10}},
    		{ID: 9, Customer: "ana", Region: "apac", Total: 1200, SKUs: []int64{20, 30}, Tags: []string{"rush", "gift"}},
    		{ID: 4, Customer: "cy", Region: "eu", Total: 80, SKUs: []int64{20}},
    	}
    }

    func ids(orders []exercise.Order) []int64 {
    	var out []int64
    	for _, o := range orders {
    		out = append(out, o.ID)
    	}
    	return out
    }

    func TestRegionsAreDistinctAndSorted(t *testing.T) {
    	got := exercise.Regions(report())
    	want := []string{"apac", "eu", "us"}
    	if !slices.Equal(got, want) {
    		t.Errorf("Regions = %q, want %q", got, want)
    	}
    }

    func TestRegionsOfAnEmptyReportIsEmpty(t *testing.T) {
    	if got := exercise.Regions(nil); len(got) != 0 {
    		t.Errorf("Regions(nil) = %q, want no regions", got)
    	}
    }

    func TestCustomersKeepFirstSeenOrder(t *testing.T) {
    	got := exercise.Customers(report())
    	want := []string{"ana", "bo", "cy"}
    	if !slices.Equal(got, want) {
    		t.Errorf("Customers = %q, want %q", got, want)
    	}
    }

    func TestSKUsAreDistinctInFirstSeenOrder(t *testing.T) {
    	got := exercise.SKUs(report())
    	want := []int64{30, 10, 20}
    	if !slices.Equal(got, want) {
    		t.Errorf("SKUs = %v, want %v", got, want)
    	}
    }

    func TestHasTag(t *testing.T) {
    	orders := report()
    	if !exercise.HasTag(orders[2], "gift") {
    		t.Errorf("HasTag(order 9, %q) = false, want true", "gift")
    	}
    	if exercise.HasTag(orders[1], "gift") {
    		t.Errorf("HasTag(order 3, %q) = true, want false", "gift")
    	}
    }

    func TestFlaggedKeepsReportOrder(t *testing.T) {
    	got := ids(exercise.Flagged(report(), []int64{4, 7, 100}))
    	want := []int64{7, 4}
    	if !slices.Equal(got, want) {
    		t.Errorf("IDs of Flagged(report, [4 7 100]) = %v, want %v", got, want)
    	}
    }

    func TestLargestFirstBreaksTiesByID(t *testing.T) {
    	got := ids(exercise.LargestFirst(report()))
    	want := []int64{7, 9, 3, 4}
    	if !slices.Equal(got, want) {
    		t.Errorf("IDs of LargestFirst(report) = %v, want %v", got, want)
    	}
    }

    func TestLargestFirstLeavesTheInputAlone(t *testing.T) {
    	orders := report()
    	exercise.LargestFirst(orders)
    	if got, want := ids(orders), []int64{7, 3, 9, 4}; !slices.Equal(got, want) {
    		t.Errorf("input IDs after LargestFirst = %v, want them unchanged: %v", got, want)
    	}
    }
forbid:
  - pattern: '"sort"'
    message: "Use the slices package: slices.Sort, or slices.SortFunc with cmp.Compare. sort.Slice takes any and swaps through reflection."
  - pattern: '\bfunc\s+(?:containsString|containsInt64|uniqueStrings|uniqueInt64s)\b'
    message: "These helpers are one generic function each, and slices already has Contains."
  - pattern: '==[^\n{]*\{\s*return\s+true\b'
    message: "A loop that compares with == and returns true is slices.Contains (or slices.Index)."
  - pattern: 'func\s+\w+\s*\(\s*\w+\s+\[\](?:string|int64)\s*\)\s*\[\](?:string|int64)'
    message: "A helper written for one element type, needed for another: write it once with a type parameter."
  - pattern: 'map\[(?:string|int64)\]'
    message: "A map keyed by one concrete element type is a set written for that type only: deduplicate in one generic function."
hints:
  - "`slices.Sort(regions)` followed by `slices.Compact(regions)` gives the sorted distinct values."
  - "`func unique[T comparable](xs []T) []T` with a `map[T]struct{}` of the values seen so far serves both `Customers` and `SKUs`."
  - "`cmp.Or(cmp.Compare(b.Total, a.Total), cmp.Compare(a.ID, b.ID))` sorts by total descending, then by ID; `slices.Clone` makes the copy."
```

```exercise
id: events-as-iterator
title: "Fix it: a generator that leaks when the loop stops early"
prompt: |
  `Events` walks a paginated audit log the way a Python generator would:
  a goroutine fetches pages and sends events down a channel, and callers
  `range` over it. Ranging to the end works. But a caller that stops
  early, which is most callers ("find the first failed login"), leaves
  the goroutine blocked on a send forever, and it has already fetched a
  page nobody asked for. A second loop over the same value gets nothing.

  Make `Events` return an `iter.Seq[Event]` instead. The tests range
  over it exactly as they ranged over the channel, so they do not change.
  Done when the tests pass: every event in order, no page fetched before
  the loop reaches it, no goroutine left behind after a `break`, and the
  same value can be ranged over twice.
languages: [go]
starter:
  go: |
    package exercise

    // Event is one entry in an audit log.
    type Event struct {
    	ID   int
    	Kind string
    }

    // Events yields every event in the audit log, in order. fetch(page) returns
    // the events on that page, counting from 0; an empty page means the log has
    // ended. Pages are fetched only as the caller's loop reaches them.
    func Events(fetch func(page int) []Event) <-chan Event {
    	out := make(chan Event)
    	go func() {
    		defer close(out)
    		for page := 0; ; page++ {
    			events := fetch(page)
    			if len(events) == 0 {
    				return
    			}
    			for _, e := range events {
    				out <- e
    			}
    		}
    	}()
    	return out
    }
test_file:
  go: |
    package exercise

    import (
    	"runtime"
    	"slices"
    	"testing"
    	"testing/synctest"
    )

    // Each test runs in a synctest bubble, which knows every goroutine the code
    // starts: one still blocked when the test ends fails it, with its stack.

    // auditLog serves pages of events and counts the fetches.
    type auditLog struct {
    	pages   [][]Event
    	fetches int
    }

    func (l *auditLog) fetch(page int) []Event {
    	l.fetches++
    	if page < len(l.pages) {
    		return l.pages[page]
    	}
    	return nil
    }

    func threePages() *auditLog {
    	return &auditLog{pages: [][]Event{
    		{{1, "login"}, {2, "login-failed"}},
    		{{3, "login"}, {4, "export"}},
    		{{5, "logout"}},
    	}}
    }

    func idsOf(events []Event) []int {
    	var ids []int
    	for _, e := range events {
    		ids = append(ids, e.ID)
    	}
    	return ids
    }

    func TestYieldsEveryEventInOrder(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		log := threePages()
    		var got []Event
    		for e := range Events(log.fetch) {
    			got = append(got, e)
    		}
    		if ids, want := idsOf(got), []int{1, 2, 3, 4, 5}; !slices.Equal(ids, want) {
    			t.Errorf("event IDs = %v, want %v", ids, want)
    		}
    		if log.fetches != 4 {
    			t.Errorf("fetches = %d, want 4 (three pages, then the empty one)", log.fetches)
    		}
    	})
    }

    func TestAnEmptyLogYieldsNothing(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		log := &auditLog{}
    		for e := range Events(log.fetch) {
    			t.Errorf("got event %v from an empty log, want none", e)
    		}
    	})
    }

    func TestStopsFetchingWhenTheLoopStops(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		log := threePages()
    		for e := range Events(log.fetch) {
    			if e.Kind == "login-failed" {
    				break // the last event on page 0
    			}
    		}
    		synctest.Wait() // let anything still running catch up
    		if log.fetches != 1 {
    			t.Errorf("fetches after stopping at the last event of page 0 = %d, want 1", log.fetches)
    		}
    	})
    }

    func TestLeavesNoGoroutineBehindAfterBreak(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		before := runtime.NumGoroutine()
    		for range Events(threePages().fetch) {
    			break
    		}
    		synctest.Wait()
    		if n := runtime.NumGoroutine() - before; n != 0 {
    			t.Errorf("goroutines still blocked after the loop broke: %d, want 0", n)
    		}
    	})
    }

    func TestCanBeRangedTwice(t *testing.T) {
    	synctest.Test(t, func(t *testing.T) {
    		events := Events(threePages().fetch)
    		var first, second []Event
    		for e := range events {
    			first = append(first, e)
    		}
    		for e := range events {
    			second = append(second, e)
    		}
    		if a, b := idsOf(first), idsOf(second); !slices.Equal(a, b) {
    			t.Errorf("second loop over the same Events value got %v, want what the first got: %v", b, a)
    		}
    	})
    }
hints:
  - "An `iter.Seq[Event]` is a `func(yield func(Event) bool)`. The loop body becomes a call to `yield`; a `break` makes `yield` return false."
  - "No goroutine and no channel: fetch a page, then call `yield` for each event on it."
  - "When `yield` returns false, return at once. If you keep going, the runtime panics with `range function continued iteration`."
```

## Senior signals

- You read a constraint as a type set and can say why `any` rejects `==`, why a numeric constraint needs `~`, and why `S ~[]E` preserves the caller's slice type.
- You ask what a type parameter buys before approving one: identical code over several types earns it; a method call, a per-type implementation or a single instantiation does not.
- You know the generic standard library by heart (`slices`, `maps`, `cmp`, `min`/`max`/`clear`, `OnceValue`, `atomic.Pointer`) and delete hand-written versions on sight.
- You explain Go's implementation, GC shape stenciling with dictionaries, and predict from it that operators are free and methods through a constraint cost an indirect call, as measured.
- You return an `iter.Seq` instead of a channel or a throwaway slice, check every `yield`, and document single-use iterators.
- You know what changed when: `Delete`'s zeroing in 1.22, iterators in 1.23, generic methods in 1.27 and the `go.mod` line they need.

## Check yourself

```quiz
- q: |-
    What does this program print?

    ```go
    func countdown(yield func(int) bool) {
    	for i := 3; i > 0; i-- {
    		fmt.Println("yielding", i)
    		if !yield(i) {
    			fmt.Println("stopped")
    			return
    		}
    	}
    	fmt.Println("done")
    }

    func main() {
    	for n := range countdown {
    		if n == 2 {
    			break
    		}
    		fmt.Println("got", n)
    	}
    ```
  options: ["`yielding 3`, `got 3`, `yielding 2`, `done`", "`yielding 3`, `got 3`, then a panic at the `break`", "`yielding 3`, `got 3`, `yielding 2`, `stopped`, `done`", "`yielding 3`, `got 3`, `yielding 2`, `stopped`"]
  answer: 3
  explanation: >-
    The loop body runs inside yield. When it reaches break, yield returns false, so countdown prints "stopped" and returns; "done" is printed only when the for loop inside countdown runs to the end, which it no longer does. Nothing panics because countdown checks yield's result; an iterator that ignored it and called yield again would panic with "range function continued iteration".
- q: |-
    A reviewer reads this function. Which change do they ask for?

    ```go
    // Record logs any value that can describe itself.
    func Record[T fmt.Stringer](v T) {
    	log.Println("audit:", v.String())
    }
    ```
  options: ["Replace the type parameter with an `fmt.Stringer` parameter", "Constrain `T` by `~string` so that plain strings can be logged too", "Constrain `T` by `any` and use a type switch for the common types", "Make `Record` a generic method on a logger type, as Go 1.27 allows"]
  answer: 0
  explanation: >-
    The function only calls a method on the value, which is the case Ian Lance Taylor's "When To Use Generics" says belongs to an interface: func Record(v fmt.Stringer) accepts the same arguments, reads more simply and is no slower, since a method called through a constraint goes through the dictionary like an interface call. A tilde constraint would remove the String method from what T guarantees, any with a type switch is the shape Google's guide warns about, and a generic method changes the namespace, not the problem.
- q: |-
    On Go 1.27, what does this print?

    ```go
    func main() {
    	s := []int{1, 2, 3, 4}
    	t := slices.Delete(s, 1, 2)
    	fmt.Println(t, s)
    }
    ```
  options: ["`[1 3 4] [1 3 4 0]`", "`[1 3 4] [1 3 4 4]`", "`[1 3 4] [1 3 4]`", "`[1 3 4] [1 2 3 4]`"]
  answer: 0
  explanation: >-
    Delete works in place: it shifts 3 and 4 left in the shared backing array and returns a slice of length 3, so s, still of length 4, sees the shifted elements. Since Go 1.22, Delete also zeroes the vacated tail, so s's last element is 0; before 1.22 it was a stale 4. A Python list slice would leave the original untouched, which is why holding the old slice after Delete is a bug.
- q: >-
    Measured on 10,000 elements, which of these generic calls runs as fast as the equivalent hand-written loop for its concrete type?
  options: ["None of them: every generic call pays for a dictionary", "`total[T Pricer]` on `[]Item`, calling `Price()`", "`total[T Pricer]` on `[]*PItem`, calling `Price()`", "`slices.Contains` on a `[]int`"]
  answer: 3
  explanation: >-
    Go compiles one body per GC shape and passes a dictionary. Operators on a shape such as == on int compile to direct code, so slices.Contains matched the hand loop at 0.18 ns per element. A method called through a constraint is an indirect call via the dictionary, whether the type argument is a value or a pointer: about 0.8 ns against 0.25 ns for the concrete loop, where Price was inlined.
- q: |-
    What should a reviewer ask for in this function?

    ```go
    // Rows streams the result of a query to the caller.
    func Rows(db *sql.DB, query string) <-chan Row {
    	out := make(chan Row)
    	go func() {
    		defer close(out)
    		rows, err := db.Query(query)
    		if err != nil {
    			return
    		}
    		defer rows.Close()
    		for rows.Next() {
    			var r Row
    			if rows.Scan(&r.ID, &r.Name) == nil {
    				out <- r
    			}
    		}
    	}()
    ```
  options: ["Return an `iter.Seq2[Row, error]` and loop over the rows without a goroutine", "Give the channel a buffer of 100 so that the goroutine never blocks", "Call `runtime.Gosched` inside the loop so the caller can keep up", "Have the caller close the channel when it stops reading early"]
  answer: 0
  explanation: >-
    A caller that breaks out of its loop leaves the goroutine blocked on a send forever, holding the rows and their connection, and errors from Query and Scan are swallowed. An iter.Seq2[Row, error] runs on the caller's goroutine, stops when the loop breaks (closing the rows on the way out), and yields errors to the caller. A buffer only delays the block, Gosched changes nothing, and a receiver closing a channel makes the sender's next send panic.
```
