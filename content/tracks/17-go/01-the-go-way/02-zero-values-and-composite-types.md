---
slug: zero-values-and-composite-types
title: "Zero values and composite types: what a copy copies"
description: Design types whose zero value works, know what assigning a struct copies and what it shares, trace append's aliasing with real addresses and capacities, measure slice growth and preallocation on Go 1.27, choose nil or empty slices on purpose, and use maps without the nil-map panic, the field-assignment error or an order you were never promised.
minutes: 55
difficulty: medium
tags: [go, golang, zero-values, slices, maps, append, aliasing, structs, json, languages]
---
A Python service keeps a small in-memory rate limiter per tenant. In Python an attribute does not exist until something assigns it, and every name is a reference to an object, so the class creates everything in `__init__` and nobody thinks about copies:

```python
class Limits:
    def __init__(self):
        self.per_route = {}
        self.blocked = []

    def block(self, route: str) -> None:
        self.blocked.append(route)
```

The first-month Go port keeps the shape: a constructor that makes every field, because a field nobody assigned feels like `None`, and a habit of passing the struct by value because it looks small:

```go
type Limits struct {
	PerRoute map[string]int
	Blocked  []string
}

func NewLimits() Limits {
	return Limits{PerRoute: map[string]int{}, Blocked: []string{}}
}

// withBlocked returns a copy of l that also blocks route.
func withBlocked(l Limits, route string) Limits {
	l.Blocked = append(l.Blocked, route)
	return l
}
```

Both habits misread Go's value semantics, in opposite directions. The constructor is unnecessary: a Go field is never "unset", it holds its type's zero value, and Go's types are designed so that most zero values work. The copy is not a copy: `withBlocked` receives its own `Limits`, but the `Blocked` slice inside it still points at the caller's backing array, so whether the caller's data changes depends on a capacity nobody looked at. Reviewers flag the first as noise. The second ships, and turns up months later as two tenants sharing a blocklist. Build a base with three blocked routes, then derive two tenants from it:

```go
base := NewLimits()
for _, r := range []string{"/admin", "/debug", "/metrics"} {
	base = withBlocked(base, r)
}
tenantA := withBlocked(base, "/export")
tenantB := withBlocked(base, "/billing")
fmt.Println("tenant A blocks:", tenantA.Blocked)
fmt.Println("tenant B blocks:", tenantB.Blocked)
```

```text
tenant A blocks: [/admin /debug /metrics /billing]
tenant B blocks: [/admin /debug /metrics /billing]
```

Tenant A asked to block `/export` and got `/billing` instead.

This lesson is about both: zero values that work, and exactly what Go copies when you assign a struct, pass a slice or store a map. It goes well past the "Slices share memory" section of [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials), and assumes the value-and-reference vocabulary of [Values, references and mutation](/learn/foundations/how-code-runs/values-references-and-mutation). Every number was measured with Go 1.27.1 on a 32-thread Ryzen 9 9950X3D under WSL2.

## Every type has a zero value, and the zero value is a value

Python has one "nothing", `None`, and a variable either refers to an object or raises `NameError`. Go has no uninitialised variables at all. The specification's section "The zero value" says that when storage is allocated "and no explicit initialization is provided, the variable or value is given a default value": `false`, `0`, `""`, and `nil` for pointers, functions, interfaces, slices, channels and maps, applied recursively through structs and arrays.

```go
var (
	n   int
	f   float64
	s   string
	b   bool
	p   *int
	sl  []int
	m   map[string]int
	ch  chan int
	fn  func()
	err error
	arr [3]int
	a   Account
)
fmt.Printf("%v %v %q %v %v\n", n, f, s, b, p)
fmt.Println(sl == nil, m == nil, ch == nil, fn == nil, err == nil)
fmt.Printf("%v\n%+v\n", arr, a)
```

```text
0 0 "" false <nil>
true true true true true
[0 0 0]
{ID: Seats:0 Active:false Tags:[] Limits:map[] Owner:<nil>}
```

Notice the last line: `fmt` prints a nil slice as `[]` and a nil map as `map[]`. Printing will not tell you which you have; `== nil` will.

The six `nil`s are not the same thing. A nil pointer, function, interface or channel is unusable (dereference it, call it or a method on it, or send on it, and you panic or block forever). A nil slice or map is a usable empty collection for reading: `len` is 0, `range` runs zero times, lookups return the zero value. The difference between these zero values decides what "ready to use" means for each type.

## Make the zero value useful

"Make the zero value useful" is one of Rob Pike's Go Proverbs, and Effective Go's section "Allocation with new" gives the design rule behind it: "it's helpful to arrange when designing your data structures that the zero value of each type can be used without further initialization." The standard library does this everywhere. Effective Go cites two: `bytes.Buffer`, whose documentation says "the zero value for Buffer is an empty buffer ready to use", and `sync.Mutex`, which "does not have an explicit constructor or Init method", because its zero value is an unlocked mutex. `strings.Builder` and `sync.WaitGroup` follow the same rule.

The property is transitive, and that is its payoff. A struct whose fields all have useful zero values has one too, so a type that holds a `Tally` needs no constructor for it. Here is a type designed that way:

```go
// A Tally counts occurrences of keys. Its zero value is an empty tally,
// ready to use, and safe for concurrent use.
type Tally struct {
	mu     sync.Mutex
	counts map[string]int
}

// Add records n more occurrences of key.
func (t *Tally) Add(key string, n int) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.counts == nil {
		t.counts = make(map[string]int) // the only write that needs a made map
	}
	t.counts[key] += n
}

// Count reports how many times key has been added.
func (t *Tally) Count(key string) int {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.counts[key] // reading a nil map is fine: it is empty
}

// A Server holds a Tally as a plain field: nothing to initialise.
type Server struct {
	hits Tally
}
```

Three design choices make it work. The mutex is a value, not a pointer, so its zero value is a working lock. The map is made lazily on the first write, the one operation a nil map cannot do. And the methods have pointer receivers, so the lazily made map is stored in the caller's `Tally`, not in a copy (the next lesson explains receivers). The result is that `var s Server` is a complete, working server.

Back in the port, `NewLimits` makes an empty slice that was already usable as nil, and a map that only writes need. Give `Limits` methods that make the map on first write, as `Tally` does, and the constructor can go: `var l Limits` is the empty value. A reviewer reads a constructor as a claim that the zero value is *not* usable, so an unnecessary one misleads.

A constructor is needed anyway when the zero value cannot be valid: a required dependency (a database handle, a clock), an invariant between fields (a limit that must be positive), resources to acquire, or a goroutine to start. The decision, and the shapes constructors take (`New`, functional options), belong to [Composition over inheritance](/learn/go/the-go-way/composition-over-inheritance). Here the rule is narrower: if the type can have a useful zero value, give it one, and say so in its doc comment, as `Tally` does.

## Structs are values: what a copy copies

In Python, `b = a` makes a second name for one object. In Go, `b := a` for a struct copies the struct: every field, word by word. That is the whole rule, and the surprises come from what those words are. An `int` field is the number. A `string` field is a pointer and a length to immutable bytes, so sharing them is harmless. A slice field is a three-word header pointing at a backing array. A map field is a single pointer to the runtime's hash table. A pointer field is an address. Copying the struct copies those words, not what they point at. Go's struct assignment is Python's `copy.copy`, never `b = a` and never `copy.deepcopy`.

```go
type Team struct {
	Name    string
	Seats   int
	Members []string
	Roles   map[string]string
}

// rename gets a copy of the Team; the caller's Name does not change.
func rename(t Team, name string) { t.Name = name }

func main() {
	a := Team{Name: "core", Seats: 3, Members: make([]string, 2, 4), Roles: map[string]string{}}
	a.Members[0], a.Members[1] = "ana", "bo"

	b := a // copies Name, Seats, the slice header and the map handle
	b.Name = "platform"
	b.Seats = 5
	b.Members[0] = "cy"                  // writes the backing array both headers point to
	b.Members = append(b.Members, "dee") // fits in the capacity: writes slot 2, a's length is still 2
	b.Roles["ana"] = "admin"             // one map, two handles
	rename(a, "renamed")

	fmt.Printf("a: %s %d %v %v\n", a.Name, a.Seats, a.Members, a.Roles)
	fmt.Printf("b: %s %d %v %v\n", b.Name, b.Seats, b.Members, b.Roles)
	fmt.Println("a.Members[:3]:", a.Members[:3])
}
```

```text
a: core 3 [cy bo] map[ana:admin]
b: platform 5 [cy bo dee] map[ana:admin]
a.Members[:3]: [cy bo dee]
```

Read it field by field. `Name` and `Seats` were copied, so `a` kept its own; `rename` changed only its parameter. `Members[0]` was written through `b`'s header into the array both headers share, so `a` sees `cy`. The `append` wrote `dee` into slot 2 of that same array, because there was room, and changed only `b`'s length: `a` still has length 2 and does not "see" `dee`, but reslicing `a` up to its capacity shows the slot was overwritten. `Roles` is one map with two handles. This is precisely the `withBlocked` bug from the opening: the function's copy appended into the caller's array.

Arrays are the exception that proves the rule. An array's elements *are* its value, so assignment copies them all, and arrays of comparable elements compare with `==`:

```go
x := [3]int{1, 2, 3} // an array: the three ints are the value
y := x               // copies all three
y[0] = 9
fmt.Println(x, y, x == y)

s := x[:] // a slice: a view of x's memory
s[0] = 7
fmt.Println(x, len(s), cap(s))
```

```text
[1 2 3] [9 2 3] false
[7 2 3] 3 3
```

Use an array when the length is part of the meaning (a `[32]byte` digest, a fixed-size key you want to use as a map key, which a slice cannot be). Use a slice for everything else.

## Slices: a header over shared memory

A slice is a 24-byte header (`unsafe.Sizeof` on a `[]int` reports 24 on amd64): a pointer to an element of a backing array, a length, and a capacity, which is how many elements the array has from that pointer onwards. Slicing (`s[i:j]`) makes a new header over the same array. `append(s, v)` writes `v` at index `len(s)` *if* `len(s) < cap(s)`, and returns a header with the length increased by one; otherwise it allocates a bigger array, copies, writes, and returns a header pointing at the new array.

That condition depends on a run-time number, which is what makes `append` aliasing hard to see in review. Here are both outcomes, with each header printed (`%p` on a slice prints its backing array's address):

```go
// show prints a slice header: its length, capacity and the address of the
// backing array (%p on a slice prints the address of its first element).
func show(name string, s []int) {
	fmt.Printf("%-4s len=%d cap=%d array=%p %v\n", name, len(s), cap(s), s, s)
}

func main() {
	base := make([]int, 3, 4) // one spare slot
	copy(base, []int{1, 2, 3})
	a := append(base, 10)
	b := append(base, 20)
	show("base", base)
	show("a", a)
	show("b", b)

	full := []int{1, 2, 3} // no spare slot
	c := append(full, 10)
	d := append(full, 20)
	show("full", full)
	show("c", c)
	show("d", d)
}
```

```text
base len=3 cap=4 array=0x3e78ca5a6000 [1 2 3]
a    len=4 cap=4 array=0x3e78ca5a6000 [1 2 3 20]
b    len=4 cap=4 array=0x3e78ca5a6000 [1 2 3 20]
full len=3 cap=3 array=0x3e78ca5b2000 [1 2 3]
c    len=4 cap=6 array=0x3e78ca5b4000 [1 2 3 10]
d    len=4 cap=6 array=0x3e78ca5b4030 [1 2 3 20]
```

Trace the first half, one step per line:

| Step | Statement | Header returned | Array `…6000` slots 0 to 3 |
|---|---|---|---|
| 1 | `base := make([]int, 3, 4)`, copy | base: len 3, cap 4, `…6000` | 1 2 3 _ |
| 2 | `a := append(base, 10)` | len 3 < cap 4: write slot 3; a: len 4, `…6000` | 1 2 3 **10** |
| 3 | `b := append(base, 20)` | base still has len 3 < cap 4: write slot 3 again; b: len 4, `…6000` | 1 2 3 **20** |
| 4 | print `a` | a reads slot 3 of the shared array | `a[3]` is 20, not 10 |

In the second half, `full` has no spare capacity, so each `append` allocated its own array (two different addresses, `…4000` and `…4030`), with capacity 6, and `c` and `d` diverged as a Python programmer expects. Same code, opposite behaviour, decided by a capacity set somewhere else. The rule that follows: **an `append` to a slice you did not allocate may write into memory someone else is reading.** The Go essentials lesson states it; the trace shows why no amount of staring at the call site tells you which case you are in.

Two tools make the outcome certain instead of capacity-dependent. The full slice expression `s[lo:hi:max]` (in the specification's "Full slice expressions") sets the capacity of the result to `max - lo`, so a sub-slice cannot be appended into its parent. And `slices.Clone` (Go 1.21) copies into a fresh array that no one else holds:

```go
// leaky returns the first two elements, and the rest of xs's capacity with them.
func leaky(xs []int) []int { return xs[:2] }

// capped returns the first two elements with capacity 2: an append must copy.
func capped(xs []int) []int { return xs[:2:2] }

func main() {
	xs := []int{1, 2, 3, 4}
	h := append(leaky(xs), 99)
	fmt.Println(xs, h, cap(leaky(xs)))

	ys := []int{1, 2, 3, 4}
	k := append(capped(ys), 99)
	fmt.Println(ys, k, cap(capped(ys)))

	base := []int{1, 2, 3}
	mine := append(slices.Clone(base), 4) // Clone: a new array nobody else holds
	fmt.Println(base, mine)
}
```

```text
[1 2 99 4] [1 2 99] 4
[1 2 3 4] [1 2 99] 2
[1 2 3] [1 2 3 4]
```

`leaky`'s caller overwrote `xs[2]` without ever indexing `xs`. Use `s[lo:hi:hi]` when you hand out a view and want appends to it to copy; use `slices.Clone` when you store or return data whose owner may keep writing (the first exercise is that bug in a tree walk). Uber's Go style guide (one company's conventions) has a section for this, "Copy Slices and Maps at Boundaries": a slice or map you store from an argument, or return from your internals, is shared with someone you do not control.

### How `append` grows, measured

When `append` must reallocate, how much bigger is the new array? The runtime's rule (`nextslicecap` in `runtime/slice.go`) doubles the capacity below 256 elements and above that adds a quarter plus 192 elements, a smooth slide from 2× towards 1.25×. Then the allocator rounds the byte size up to its next size class, which is why measured factors wander. Appending one element at a time to a nil slice that escapes to the heap:

```text
[]int, heap: 1 2 (x2.00) 4 (x2.00) 8 (x2.00) 16 (x2.00) 32 (x2.00) 64 (x2.00) 128 (x2.00) 256 (x2.00) 512 (x2.00) 848 (x1.66) 1280 (x1.51) 1792 (x1.40) 2560 (x1.43) 3408 (x1.33) 5120 (x1.50) 7168 (x1.40) 9216 (x1.29) 12288 (x1.33) 16384 (x1.33) 21504 (x1.31)
[]byte, heap: 8 16 (x2.00) 32 (x2.00) 64 (x2.00) 128 (x2.00) 256 (x2.00) 512 (x2.00) 896 (x1.75) 1408 (x1.57) 2048 (x1.45) 3072 (x1.50) 4096 (x1.33) 5376 (x1.31)
[]int, stack: 4 8 (x2.00) 16 (x2.00) 32 (x2.00)
```

Trace the step after 512 ints: the formula gives 512 + (512 + 768)/4 = 832 elements, 6,656 bytes; the allocator's next size class is 6,784 bytes, which holds 848 ints, and that is the capacity you get. A `[]byte` starts at 8, not 1, because the smallest size class is 8 bytes. And a slice that never escapes its function started at 4 ints (32 bytes): the compiler gave it a small buffer on the stack to begin in, which the release notes for Go 1.25 and 1.26 describe as allocating slice backing stores on the stack "in more situations". So reaching 20,000 ints one `append` at a time costs 21 allocations and copies about 61,000 elements in total, which is why `append` is amortised O(1), and why it is still worth avoiding when you know the size.

### Preallocate when you know the length

If the final length is known, `make([]T, 0, n)` and `append`, or `make([]T, n)` and index assignment, allocate once. Collecting 10,000 16-byte IDs, seven runs of `testing.Benchmark`:

| Way | Allocations | Bytes per call | Time per call |
|---|---|---|---|
| `var ids []ID` and `append` | 17 | 685,000 | 197 to 604 µs |
| `make([]ID, 0, n)` and `append` | 1 | 164,000 | 57 to 173 µs |
| `make([]ID, n)` and `ids[i] = …` | 1 | 164,000 | 43 to 99 µs |

The times are noisy on a shared machine; the nil-slice version was the slowest in every run, by 2.4 to 5 times, and allocated four times the bytes, most of them garbage the collector must then find. The two preallocated forms were within noise of each other. Prefer `make([]T, 0, n)` with `append` when the loop might skip elements, and `make([]T, n)` with indexing when every slot is filled: the latter cannot leave a stray zero value at the end if you forget an `append`.

## nil slices and empty slices

`var s []string` is a nil slice: header `{nil, 0, 0}`. `s := []string{}` is an empty slice: a header pointing at a zero-length array. They agree on almost everything and differ in three places:

```go
var nilItems []string    // nil: no backing array
emptyItems := []string{} // empty: a backing array of length 0

// What does not differ:
fmt.Println(len(nilItems), len(emptyItems))
fmt.Println(append(nilItems, "a"), append(emptyItems, "a"))
for range nilItems {
	fmt.Println("never runs")
}
fmt.Println(nilItems, emptyItems)

// What does:
fmt.Println(nilItems == nil, emptyItems == nil)
a, _ := json.Marshal(Page{Items: nilItems})
b, _ := json.Marshal(Page{Items: emptyItems})
fmt.Println(string(a), string(b))
fmt.Println(reflect.DeepEqual(nilItems, emptyItems))

// encoding/json/v2 (Go 1.27) marshals both as an empty array.
c, _ := jsonv2.Marshal(Page{Items: nilItems})
fmt.Println(string(c))
```

```text
0 0
[a] [a]
[] []
true false
{"items":null} {"items":[]}
false
{"items":[]}
```

`len`, `append`, `range` and printing cannot tell them apart. `== nil`, `encoding/json` and `reflect.DeepEqual` (and so any test that compares with it) can. Go Code Review Comments, "Declaring Empty Slices", settles which to write: "prefer `var t []string` over `t := []string{}`", because "the nil slice is the preferred style", while noting the exception, "such as when encoding JSON objects (a nil slice encodes to null, while []string{} encodes to the JSON array [])". It adds the API rule that makes the choice safe: "avoid making a distinction between a nil slice and a non-nil, zero-length slice". Google's style decisions, "Nil slices", says the same and tells callers to test emptiness with `len(s) == 0`, never `s == nil`.

Go 1.27 changes the exception. The new `encoding/json/v2` package marshals a nil slice as `[]` and a nil map as `{}` by default (the option `FormatNilSliceAsNull` restores `null`), and the v1 package, though now built on the v2 implementation, keeps its old output. On v1, make the empty slice explicitly at the JSON boundary, in the response type's constructor or handler, and keep `var s []T` everywhere else.

### Small slices of big arrays

A slice keeps its whole backing array alive, not just the elements it can see. Keep a 16-byte prefix of fifty 1 MiB buffers, first as sub-slices and then as clones, and measure the live heap after a collection:

```text
50 sub-slices: 50.0 MiB live
50 clones:     0.0 MiB live
```

The garbage collector cannot free part of an array, so each 16-byte view pins its megabyte. This is the slice version of Python's "a reference keeps the object alive", with the twist that the object is much bigger than what you can see. When you keep a small part of a large buffer (a header from a request body, a line from a file, an ID from a parsed message) beyond the buffer's natural life, `slices.Clone` it, or for text, convert it with `string(b[:n])`, which copies.

## Maps: a handle to a table

A map value is a single pointer to the runtime's table (`unsafe.Sizeof` reports 8 bytes). Passing a map to a function, assigning it, or storing it in a struct copies the pointer, so every holder sees every write: maps are reference-like even though Go passes everything by value. There are four things to know about them that Python's `dict` does not prepare you for.

**A nil map reads as empty and panics on write.** The zero value of a map type has no table:

```go
var roles map[string]string // nil: a handle to no table

fmt.Printf("%q %d\n", roles["ana"], len(roles)) // reads see an empty map
for user := range roles {
	fmt.Println(user) // never runs
}
delete(roles, "ana") // a no-op

roles["ana"] = "admin" // a write needs a table
```

```text
"" 0
panic: assignment to entry in nil map

goroutine 1 [running]:
main.main()
	/…/nil_map.go:14 +0x166
```

That asymmetry is why `Tally` makes its map lazily on the first write and nowhere else. It is also why a struct with a map field that "always goes through the constructor" panics the first time someone uses its zero value; staticcheck's SA5000 catches the simple cases.

**Iteration order is unspecified, and the runtime varies it on purpose.** The specification, "For statements with range clause", says the order "is not specified and is not guaranteed to be the same from one iteration to the next", and the runtime starts each iteration at a random point so that no program can come to rely on one:

```go
seats := map[string]int{"ana": 1, "bo": 2, "cy": 3, "dee": 4, "eve": 5, "fay": 6}
for range 3 {
	for user := range seats {
		fmt.Print(user, " ")
	}
	fmt.Println()
}
for _, user := range slices.Sorted(maps.Keys(seats)) { // when order matters
	fmt.Print(user, " ")
}
fmt.Println()
```

```text
dee eve fay ana bo cy 
fay ana bo cy dee eve 
cy dee eve fay ana bo 
ana bo cy dee eve fay 
```

Python's `dict` has kept insertion order since 3.7, and code ported from it often depends on that silently: a CSV export whose columns come from a map, a test that compares printed output. In Go, sort the keys (`slices.Sorted(maps.Keys(m))`, Go 1.23) or keep a slice of keys alongside the map.

**A map element is not addressable.** You cannot take its address or assign to a field of a struct stored in it:

```go fails
package main

type Account struct{ Seats int }

func main() {
	accounts := map[string]Account{"ana": {Seats: 1}}
	accounts["ana"].Seats = 3
	p := &accounts["ana"]
	_ = p
}
```

```text
./map_addr.fails.go:7:2: cannot assign to struct field accounts["ana"].Seats in map
./map_addr.fails.go:8:8: invalid operation: cannot take address of accounts["ana"] (map index expression of struct type Account)
```

The reason is the table's freedom to move entries: when a map grows it rehashes entries into new storage, so a pointer to an element would dangle. `accounts["ana"]` yields a copy of the value, and assigning to a field of a temporary copy would be a silent no-op, so the compiler refuses. Two fixes, with different semantics:

```go
accounts := map[string]Account{"ana": {Seats: 1}}
a := accounts["ana"] // a copy of the value
a.Seats = 3
accounts["ana"] = a // write the copy back
fmt.Println(accounts["ana"].Seats)

byPtr := map[string]*Account{"ana": {Seats: 1}}
byPtr["ana"].Seats = 3 // the map holds a pointer; the struct is elsewhere
fmt.Println(byPtr["ana"].Seats)
```

Read-modify-write keeps values in the map (no extra allocation per entry, and a copy handed out cannot change the map). A map of pointers allows in-place updates, and also lets anyone holding a pointer change an entry behind the map's back. Choose by whether entries should be shared.

**The standard library now has the helpers.** Go 1.21 added the `clear` built-in (it deletes every entry of a map, and zeroes the elements of a slice without changing its length) and the `slices` and `maps` packages; Go 1.23 added iterator functions such as `maps.Keys` and `slices.Sorted`. Hand-written `contains`, `keys`, `indexOf` and `equal` helpers are now review comments: `slices.Contains`, `maps.Keys`, `slices.Index`, `maps.Equal`.

**Sets are maps.** Go has no set type. The two conventional spellings are `map[T]struct{}` and `map[T]bool`. The usual argument for `struct{}` is memory, so it was measured: one million keys took 53.2 MiB as `map[string]bool` and 53.3 MiB as `map[string]struct{}`, and 36.0 MiB either way with `int64` keys. On Go 1.27 there is no difference, because the map stores each key and value together in a slot struct and Go pads a struct whose last field has size zero: `unsafe.Sizeof` gives 24 bytes for both `struct{ k string; v bool }` and `struct{ k string; v struct{} }`. Google's guide, "Least mechanism", already says "a boolean-valued map (e.g., `map[string]bool`) often suffices"; it reads better at the call site (`if seen[x]`). Use `struct{}` when a third state would confuse, since `false` in a `map[T]bool` is a value someone can store.

## `new`, `make` and composite literals

Go has three ways to create a value, and reviewers expect each in its place:

```go
var c Config                              // a zero Config, ready for later use
p := &Config{Retries: 3}                  // a pointer to a value whose fields you know
q := new(Config)                          // a pointer to a zero Config (&Config{} is the same)
hosts := []string{"db-1", "db-2"}         // a literal: you know the elements
seen := make(map[string]bool, len(hosts)) // make: a map you will fill
ids := make([]int, 0, len(hosts))         // make: a slice with a known capacity
retries := new(5)                         // Go 1.26+: a pointer to an initialised value
```

`make` creates only slices, maps and channels, the three types whose zero value is a nil handle, and returns the value, not a pointer. `new(T)` returns a pointer to a zero `T`; Effective Go notes that `new(File)` and `&File{}` "are equivalent". Since Go 1.26, `new` also takes an expression, so `new(5)` is an `*int` pointing at 5: the long-awaited answer to optional fields such as `Retries *int` without a helper function. Google's best practices, "Declaring variables with zero values" and "Composite literals", give the reviewer's view: declare with `var` "when you want to convey an empty value that is ready for later use", use a composite literal "when you know initial elements or members", and for a pointer to a zero value either form is fine. Uber's guide prefers `&T{}` over `new(T)` for consistency with literals that set fields.

## Strings are immutable byte sequences

A Go `string` is a read-only pointer and length, 16 bytes, over UTF-8 bytes; it is not a sequence of characters as a Python `str` is. `len(s)` counts bytes, `s[i]` is a byte, and slicing is by byte offset, so it can cut a character in half. `range` over a string decodes UTF-8 and yields runes (code points) with their byte offsets. Converting between `string` and `[]byte` copies, because strings are immutable and byte slices are not. To build a string from pieces, use `strings.Builder`, whose zero value is ready and which grows one buffer instead of allocating a new string at every `+=`:

```go
s := "café"
fmt.Println(len(s), utf8.RuneCountInString(s), s[3], s[3:5])
for i, r := range s {
	fmt.Printf("%d:%c ", i, r)
}
fmt.Println()
```

```text
5 4 195 é
0:c 1:a 2:f 3:é 
```

`len` is 5 for four characters, `s[3]` is 195, the first byte of `é`, and the loop's offsets skip from 3 to the end because `é` is two bytes.

## What the community settled on, and where it still argues

Settled: make zero values useful (Effective Go, the proverb, and the standard library's own types); prefer `var s []T` for an empty slice and never make an API depend on nil versus empty (Go Code Review Comments, Google's decisions); do not rely on map order; clone slices and maps you store from, or return to, code you do not control.

Four questions still come up in review:

- **Preallocate always, or only when it matters?** Uber's guide says "where possible, provide capacity hints". Google's best practices, "Size hints", says "most code does not need a size hint or preallocation" and warns that over-preallocating can waste memory. The measurements above support both: four times the bytes when you skip it, and no readable difference in a loop of ten. This course's position: preallocate when the final length is known from the input (`len(in)`, converting a map to a slice), and leave guesses out.
- **`new(T)` or `&T{}`?** Google accepts both; Uber prefers `&T{}`. This course uses `&T{}` for structs, because it is the same form as a literal that sets fields, and `new` for the Go 1.26 `new(value)` form, which has no literal equivalent.
- **`map[T]struct{}` or `map[T]bool`?** The memory argument is gone on Go 1.27, as measured. This course defaults to `map[T]bool` for local sets and accepts either; pick one per codebase.
- **nil or empty in JSON responses?** With encoding/json v1, teams split between making empty slices at every boundary and annotating response types. Go 1.27's v2 package makes `[]` the default; this course's position is to make the empty value explicit in the response type on v1 and to drop that code when the service moves to v2.

## When to break the rule

- **The zero value cannot be valid.** A type that needs a dependency or an invariant gets a constructor, and its doc comment says the zero value is not usable. Do not fake usefulness with lazy defaults that hide a missing dependency.
- **The empty slice is part of the contract.** JSON on v1, a protocol that distinguishes "no list" from "empty list", a database driver that maps nil to `NULL`. Make the empty slice explicitly there, with a comment.
- **You need a copy, not a view.** In a hot path that slices a large buffer, views are cheaper; outside it, or when the result outlives the buffer, clone.
- **The array is the point.** Fixed-size keys, digests and small vectors are arrays, copied and compared by value on purpose.

## How it fails in production

**Records that change after they are stored.** Symptom: a batch of exported rows, or the paths in a tree, end with the same last element, but only for some inputs. Diagnosis: print `len`, `cap` and `%p` of the stored slices; two that share an address share an array, and a later `append` with spare capacity wrote into it. Fix: `slices.Clone` what you store, or hand out `s[lo:hi:hi]`.

**Memory that tracks the size of what you read, not what you keep.** Symptom: heap in use grows with traffic volume, while the data structure you keep is small. Diagnosis: the heap profile's `inuse_space` attributes the memory to the function that *allocated* the large buffer (the reader), not to the code that kept a sub-slice, which is why it is confusing. Fix: clone the small part, as measured above: 50 MiB to nothing.

**`assignment to entry in nil map` in a path the tests never took.** Symptom: a panic on the first write after a deploy, from a struct built with a literal or its zero value instead of the constructor. Diagnosis: the stack names the write; the map field was never made. Fix: make the zero value useful with lazy initialisation on write, as `Tally` does, so that there is no wrong way to build the struct.

**A client that breaks on `null`.** Symptom: a mobile client crashes or shows an error on an empty list, only for new accounts. Diagnosis: the response contains `"items": null`, from a nil slice. Fix: make the empty slice at the boundary on v1, or move the endpoint to `encoding/json/v2`.

## What a reviewer flags

- **A constructor whose only job is to make empty maps and slices.** Fix: delete it; make the zero value useful, with lazy initialisation on write where needed.
- **`append` to a slice the function received, or storing a slice it did not allocate.** Fix: `slices.Clone`, or a full slice expression when handing out a view.
- **`x := []T{}` for a slice that will be appended to.** Fix: `var x []T`, unless the empty value is part of a JSON or wire contract.
- **`if s == nil` to test emptiness.** Fix: `len(s) == 0`.
- **Output, tests or file formats that depend on map iteration order.** Fix: sort the keys.
- **`if _, ok := m[k]; ok { m[k]++ } else { m[k] = 1 }`.** Fix: `m[k]++`; the missing key reads as zero. staticcheck's S1036 reports it.
- **A small sub-slice of a large buffer kept in a long-lived structure.** Fix: clone it.
- **Hand-written `contains`, `keys` or `equal`.** Fix: the `slices` and `maps` packages.

## Exercises

```exercise
id: leaf-paths-share-an-array
title: "Fix it: the category paths that change after they are stored"
prompt: |
  `LeafPaths` walks a product taxonomy and returns the path from the root
  to every leaf. On shallow trees it is right. On deeper ones some stored
  paths end with the wrong category, as if a later sibling had written
  over them, which is exactly what happened.

  Find the line where a stored path still shares its backing array with
  the walk, and fix it so that every returned path is the caller's alone:
  nothing the walk does afterwards, and nothing a caller appends to one
  path, can change another.

  Done when the tests pass. Read the failing test's output first and
  work out, from the capacities `append` chose, why only some paths are
  corrupted.
languages: [go]
starter:
  go: |
    package exercise

    // A Category is a node in a product taxonomy.
    type Category struct {
    	Name     string
    	Children []*Category
    }

    // LeafPaths returns the path from root to every leaf category, in
    // depth-first order. For Electronics > Computers > Laptops the path is
    // ["Electronics", "Computers", "Laptops"]. A nil root has no paths.
    func LeafPaths(root *Category) [][]string {
    	var paths [][]string
    	var walk func(c *Category, path []string)
    	walk = func(c *Category, path []string) {
    		path = append(path, c.Name)
    		if len(c.Children) == 0 {
    			paths = append(paths, path)
    			return
    		}
    		for _, child := range c.Children {
    			walk(child, path)
    		}
    	}
    	if root != nil {
    		walk(root, nil)
    	}
    	return paths
    }
test_file:
  go: |
    package exercise

    import (
    	"slices"
    	"testing"
    )

    // tree builds a Category from a name and its children.
    func tree(name string, children ...*Category) *Category {
    	return &Category{Name: name, Children: children}
    }

    func check(t *testing.T, root *Category, want [][]string) {
    	t.Helper()
    	got := LeafPaths(root)
    	if !slices.EqualFunc(got, want, slices.Equal) {
    		t.Errorf("LeafPaths =\n  %q\nwant\n  %q", got, want)
    	}
    }

    func TestLeafPathsOfAWideTree(t *testing.T) {
    	check(t, tree("Books", tree("Fiction"), tree("History"), tree("Science")), [][]string{
    		{"Books", "Fiction"},
    		{"Books", "History"},
    		{"Books", "Science"},
    	})
    }

    func TestLeafPathsOfADeepTree(t *testing.T) {
    	root := tree("Electronics",
    		tree("Computers",
    			tree("Laptops", tree("Gaming"), tree("Ultrabooks")),
    			tree("Desktops")),
    		tree("Phones"))
    	check(t, root, [][]string{
    		{"Electronics", "Computers", "Laptops", "Gaming"},
    		{"Electronics", "Computers", "Laptops", "Ultrabooks"},
    		{"Electronics", "Computers", "Desktops"},
    		{"Electronics", "Phones"},
    	})
    }

    func TestLeafPathsWithManySiblingsAtDepthSix(t *testing.T) {
    	leaves := []*Category{tree("a"), tree("b"), tree("c"), tree("d")}
    	root := tree("1", tree("2", tree("3", tree("4", tree("5", leaves...)))))
    	check(t, root, [][]string{
    		{"1", "2", "3", "4", "5", "a"},
    		{"1", "2", "3", "4", "5", "b"},
    		{"1", "2", "3", "4", "5", "c"},
    		{"1", "2", "3", "4", "5", "d"},
    	})
    }

    func TestAppendingToOnePathLeavesTheOthersAlone(t *testing.T) {
    	root := tree("Garden", tree("Tools", tree("Spades"), tree("Rakes")))
    	paths := LeafPaths(root)
    	if len(paths) != 2 {
    		t.Fatalf("LeafPaths returned %d paths, want 2", len(paths))
    	}
    	_ = append(paths[0], "Long-handled") // a caller extends one path
    	if want := []string{"Garden", "Tools", "Rakes"}; !slices.Equal(paths[1], want) {
    		t.Errorf("after appending to paths[0], paths[1] = %q, want %q", paths[1], want)
    	}
    }

    func TestLeafPathsOfASingleCategory(t *testing.T) {
    	check(t, tree("Toys"), [][]string{{"Toys"}})
    }

    func TestLeafPathsOfNoTree(t *testing.T) {
    	if got := LeafPaths(nil); len(got) != 0 {
    		t.Errorf("LeafPaths(nil) = %q, want no paths", got)
    	}
    }
hints:
  - "Trace the deep tree by hand: what are len and cap of `path` when the walk reaches Laptops, and where does appending Gaming, then Ultrabooks, write?"
  - "Appending the leaf's name to `path` can write into an array the siblings share. The path you store must have an array of its own."
  - "`slices.Clone` returns a copy in a new array. Where in the walk does a path stop being temporary?"
```

```exercise
id: let-the-zero-values-work
title: "Make it idiomatic: let the zero values do the work"
prompt: |
  These five helpers were ported from Python, and every test passes. Each
  one guards against a case Go already handles with a zero value: it
  checks whether a map key exists before updating it, checks before
  deleting, compares a bool with `false`, copies slices one element at a
  time, and starts results from `[]string{}` as if a nil slice could not
  be appended to.

  Rewrite them the way a Go reviewer expects: a missing map key reads as
  its zero value, `delete` of a missing key does nothing, `append` works
  on a nil slice, and `append` takes a whole slice with `...`. Keep the
  doc comments' promises: in particular, `Concat` must not write into its
  arguments' backing arrays (one test gives `a` spare capacity to check).

  Done when the tests still pass and the checks are quiet: staticcheck's
  default checks (S1036, S1033, S1002 and S1011 report the guards and
  loops), and this exercise forbids an empty slice literal such as
  `[]string{}` in your file (Go Code Review Comments, "Declaring Empty
  Slices").
languages: [go]
starter:
  go: |
    package exercise

    import "strings"

    // GroupByDomain groups email addresses by domain, keeping their order.
    func GroupByDomain(emails []string) map[string][]string {
    	groups := make(map[string][]string)
    	for _, email := range emails {
    		_, domain, _ := strings.Cut(email, "@")
    		if _, ok := groups[domain]; ok {
    			groups[domain] = append(groups[domain], email)
    		} else {
    			groups[domain] = []string{email}
    		}
    	}
    	return groups
    }

    // CountWords counts the words in text, ignoring case.
    func CountWords(text string) map[string]int {
    	counts := make(map[string]int)
    	for _, word := range strings.Fields(strings.ToLower(text)) {
    		if _, ok := counts[word]; ok {
    			counts[word] += 1
    		} else {
    			counts[word] = 1
    		}
    	}
    	return counts
    }

    // Unique returns xs without repeats, keeping each first occurrence in order.
    func Unique(xs []string) []string {
    	seen := make(map[string]bool)
    	result := []string{}
    	for _, x := range xs {
    		if seen[x] == false {
    			seen[x] = true
    			result = append(result, x)
    		}
    	}
    	return result
    }

    // Concat returns a new slice holding the elements of a followed by those
    // of b. It never writes to a's or b's backing arrays.
    func Concat(a, b []string) []string {
    	result := []string{}
    	for _, x := range a {
    		result = append(result, x)
    	}
    	for _, x := range b {
    		result = append(result, x)
    	}
    	return result
    }

    // Forget deletes keys from m.
    func Forget(m map[string]int, keys []string) {
    	for _, k := range keys {
    		if _, ok := m[k]; ok {
    			delete(m, k)
    		}
    	}
    }
test_file:
  go: |
    package exercise

    import (
    	"maps"
    	"slices"
    	"testing"
    )

    func TestGroupByDomainKeepsOrder(t *testing.T) {
    	got := GroupByDomain([]string{"ana@a.io", "bo@b.io", "cy@a.io"})
    	want := map[string][]string{"a.io": {"ana@a.io", "cy@a.io"}, "b.io": {"bo@b.io"}}
    	if !maps.EqualFunc(got, want, slices.Equal) {
    		t.Errorf("GroupByDomain = %v, want %v", got, want)
    	}
    }

    func TestCountWordsIgnoresCase(t *testing.T) {
    	got := CountWords("The cat saw the other cat")
    	want := map[string]int{"the": 2, "cat": 2, "saw": 1, "other": 1}
    	if !maps.Equal(got, want) {
    		t.Errorf("CountWords = %v, want %v", got, want)
    	}
    }

    func TestUniqueKeepsFirstOccurrences(t *testing.T) {
    	got := Unique([]string{"b", "a", "b", "c", "a"})
    	if want := []string{"b", "a", "c"}; !slices.Equal(got, want) {
    		t.Errorf("Unique = %q, want %q", got, want)
    	}
    }

    func TestUniqueOfNothingIsEmpty(t *testing.T) {
    	if got := Unique(nil); len(got) != 0 {
    		t.Errorf("Unique(nil) = %q, want an empty result", got)
    	}
    }

    func TestConcatJoinsInOrder(t *testing.T) {
    	got := Concat([]string{"a", "b"}, []string{"c"})
    	if want := []string{"a", "b", "c"}; !slices.Equal(got, want) {
    		t.Errorf("Concat = %q, want %q", got, want)
    	}
    	if got := Concat(nil, nil); len(got) != 0 {
    		t.Errorf("Concat(nil, nil) = %q, want an empty result", got)
    	}
    }

    func TestConcatLeavesItsInputsAlone(t *testing.T) {
    	a := make([]string, 1, 4) // spare capacity after "x"
    	a[0] = "x"
    	Concat(a, []string{"y", "z"})
    	if got, want := a[:cap(a)], []string{"x", "", "", ""}; !slices.Equal(got, want) {
    		t.Errorf("a's backing array after Concat = %q, want %q (Concat wrote into it)", got, want)
    	}
    }

    func TestForgetIgnoresMissingKeys(t *testing.T) {
    	m := map[string]int{"a": 1, "b": 2}
    	Forget(m, []string{"a", "zz"})
    	if want := map[string]int{"b": 2}; !maps.Equal(m, want) {
    		t.Errorf("after Forget, m = %v, want %v", m, want)
    	}
    }
forbid:
  - pattern: '\[\]\w+\{\}'
    message: "Declare an empty slice as `var s []T`: a nil slice is ready to append to, and no test here depends on the difference (Go Code Review Comments, \"Declaring Empty Slices\")."
hints:
  - "`counts[w]++` works on a missing key, because the lookup yields 0. The same holds for `groups[d] = append(groups[d], e)`: the lookup yields a nil slice."
  - "`var result []string` is a valid empty result; `append` allocates when it needs to."
  - "For Concat, `append(a, b...)` is shorter but writes into a's spare capacity. The `slices` package has a function that always returns a new slice."
```

## Senior signals

- You design types so that `var x T` works, and you read a constructor that only makes empty collections as noise, not safety.
- You can say what a struct copy shares: the arrays behind slice fields, the tables behind map fields, and whatever pointers point to.
- You know `append`'s aliasing depends on capacity, a run-time number, so you reason about ownership (clone at the boundary, cap views with `s[lo:hi:hi]`) instead of trying to read capacities in review.
- You quote real growth and preallocation costs: doubling to 256 elements then a slide towards 1.25×, rounded to size classes; 17 allocations against 1 for 10,000 elements.
- You keep `var s []T` and `len(s) == 0` as the defaults and make empty slices explicit only at a wire boundary, and you know Go 1.27's `encoding/json/v2` changes that boundary.
- You treat map order as random, map elements as unaddressable, and nil maps as read-only, and you know why each is so.
- You measure folklore before repeating it: `map[T]struct{}` saves nothing over `map[T]bool` on Go 1.27.

## Check yourself

```quiz
- q: |-
    What does this print?

    ```go
    base := make([]string, 2, 3)
    base[0], base[1] = "git", "commit"
    a := append(base, "-m")
    b := append(base, "--amend")
    fmt.Println(a[2], b[2])
    ```
  options: ["`-m --amend`", "`-m -m`", "`--amend --amend`", "It panics: index out of range"]
  answer: 2
  explanation: >-
    base has length 2 and capacity 3, so both appends fit in the spare slot and write index 2 of the same backing array. The second append overwrites the first, and a and b are two headers over one array, so both print --amend. With capacity 2 each append would have allocated its own array and the output would be "-m --amend", which is why the result depends on a capacity set elsewhere.
- q: |-
    What does this print?

    ```go
    type Order struct {
    	ID    string
    	Items []string
    }

    func main() {
    	o := Order{ID: "A-1", Items: []string{"keyboard"}}
    	c := o
    	c.ID = "A-2"
    	c.Items[0] = "mouse"
    	fmt.Println(o.ID, o.Items[0])
    }
    ```
  options: ["`A-1 mouse`", "`A-2 mouse`", "`A-1 keyboard`", "`A-2 keyboard`"]
  answer: 0
  explanation: >-
    Assigning a struct copies its fields. ID is copied, so changing c.ID leaves o.ID alone. Items is copied too, but a slice field is a header pointing at a backing array, and both headers point at the same one, so the write through c.Items is visible through o.Items. It is Python's copy.copy, not deepcopy and not aliasing.
- q: |-
    What happens with this program?

    ```go fails
    package main

    import "fmt"

    type Stock struct{ Count int }

    func main() {
    	stock := map[string]Stock{"KB-01": {Count: 4}}
    	stock["KB-01"].Count--
    	fmt.Println(stock["KB-01"].Count)
    }
    ```
  options: ["It does not compile: the field of a map element cannot be assigned", "It prints 3", "It prints 4, because the map returned a copy", "It panics at run time: the element is not addressable"]
  answer: 0
  explanation: >-
    Map elements are not addressable, because the map may move entries when it grows, so stock["KB-01"] is a copy and changing a field of that copy would be lost. The compiler rejects it with "cannot assign to struct field stock["KB-01"].Count in map". Read the value, change it and store it back, or keep pointers in the map if entries should be updated in place.
- q: >-
    An endpoint returns `{"items": null}` when a user has no items, and the mobile client expects an array. The handler builds the list with `var items []Item` and appends. The service uses `encoding/json` (v1). Which change would a reviewer ask for?
  options: ["Check `items == nil` in every caller of the handler's helpers", "Have the client treat a missing list as an error", "Declare every slice in the codebase as `[]T{}` instead of `var s []T`", "Make the empty slice explicitly where the response is built"]
  answer: 3
  explanation: >-
    The nil-versus-empty difference matters only at the wire, so the fix belongs there: set Items to an empty slice when building the response, with a comment. Changing every declaration fights the preferred style (Go Code Review Comments, "Declaring Empty Slices") for no benefit inside the program, and code should test len(s) == 0, not s == nil. On Go 1.27, encoding/json/v2 marshals a nil slice as [] by default.
- q: |-
    A service caches page titles. Pages are about 2 MB each. What does a reviewer flag?

    ```go
    var titles = map[string][]byte{}

    // remember keeps the first line of a fetched page (pages are about 2 MB).
    func remember(url string, page []byte) {
    	end := bytes.IndexByte(page, '\n')
    	if end < 0 {
    		end = len(page)
    	}
    	titles[url] = page[:end]
    }
    ```
  options: ["Map writes need a lock when the map is a package-level variable", "The map must be made with `make` before the first write", "`IndexByte` returns a rune offset, so multi-byte titles are cut short", "Each cached title keeps its whole 2 MB page alive"]
  answer: 3
  explanation: >-
    page[:end] is a view of the page's backing array, and the garbage collector cannot free part of an array, so every title pins about 2 MB; measured, fifty 16-byte views kept 50 MiB alive. Store slices.Clone(page[:end]) or string(page[:end]). The map literal is already made, IndexByte returns a byte offset, and a lock matters only if remember runs concurrently, which the snippet does not show.
```
