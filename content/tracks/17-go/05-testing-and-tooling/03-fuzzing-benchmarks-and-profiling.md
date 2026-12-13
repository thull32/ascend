---
slug: fuzzing-benchmarks-and-profiling
title: "Fuzzing, benchmarks and profiling: let the tools find the bug and the hot line"
description: "Go's measuring tools, used the way the toolchain intends and measured on a shared machine: fuzz targets that found three real bugs in seconds, benchmarks with b.Loop that the compiler cannot delete, benchstat's medians, intervals and false positives, CPU and heap profiles that point at one line, the execution tracer for latency a CPU profile cannot see, the flight recorder, and PGO."
minutes: 55
difficulty: medium
tags: [go, golang, fuzzing, benchmarks, benchstat, pprof, profiling, execution-tracer, flight-recorder, pgo, testing]
---
A Python engineer arrives with three tools in their hands. `hypothesis` generates inputs for a property, `timeit` runs a statement many times and prints how long it took, and `cProfile` says which function the time went to. In the first month of Go the first is replaced by a few more table cases, the second by a loop around `time.Now`, and the third by nothing at all, because there is no `cProfile` to import. Here is a decoder for netstrings (a length, a colon, the bytes, a comma: `5:hello,`), written that way, with six table cases that all pass:

```go
// Decode reads one netstring from the front of b and returns its contents
// and whatever follows it.
func Decode(b []byte) (field, rest []byte, err error) {
	colon := bytes.IndexByte(b, ':')
	if colon < 0 {
		return nil, nil, errors.New("netstring: missing length")
	}
	n, err := strconv.Atoi(string(b[:colon]))
	if err != nil {
		return nil, nil, fmt.Errorf("netstring: bad length: %w", err)
	}
	body := b[colon+1:]
	if n > len(body) {
		return nil, nil, errors.New("netstring: truncated")
	}
	if body[n] != ',' {
		return nil, nil, errors.New("netstring: missing comma")
	}
	return body[:n], body[n+1:], nil
}
```

and, in the same package, a function that renders metric samples as text, timed the way `timeit` taught:

```go
// TestRenderSpeed is timeit, transliterated: the habit the lesson opens with.
func TestRenderSpeed(t *testing.T) {
	s := samples(1000)
	start := time.Now()
	for range 100 {
		Render(s)
	}
	t.Logf("Render: %v per call", time.Since(start)/100)
}
```

Both compile, both pass, and both are wrong. The decoder panics on the two-byte input `0:` (the comma check reads one byte past the end); Go's fuzzer found it in 0.01 seconds. The timing test printed 25.0, 26.7, 31.6, 30.3 and 36.2 ms per call on five runs of unchanged code, so it cannot say whether a change that moves it by 20% did anything. And when `Render` is slow, nothing says which line to change. The review comment: "Where is the fuzz target, where is the benchmark, and what did the profile say?"

Every number here was measured with Go 1.27.5 on a 32-thread Ryzen 9 9950X3D under WSL2, a machine shared with other work, which turns out to matter. The general ideas (sampling profilers, flame graphs, dead-code elimination, comparing two noisy runs) are in [Profiling and measurement](/learn/systems/performance-engineering/profiling-and-measurement), [Benchmarking pitfalls](/learn/systems/performance-engineering/benchmarking-pitfalls) and [Benchmarking reality](/learn/foundations/complexity/benchmarking-reality). This lesson is about the Go tools that implement them: `go test -fuzz`, `go test -bench`, `go tool pprof` and `go tool trace`, which ship with the toolchain, and `benchstat`, which is one `go install` away.

## Fuzzing: let the engine write the inputs

Go 1.18 added fuzzing to `go test`. A fuzz test is a function `FuzzXxx(f *testing.F)` in a `_test.go` file. It registers seed inputs with `f.Add` and passes a *fuzz target* to `f.Fuzz`: a function that takes a `*testing.T` and then one argument for each value the engine will generate. The `testing` package's "Fuzzing" section lists the types the engine can generate: `[]byte`, `string`, `bool`, `byte`, `rune`, the float and integer types. Here is the target for the decoder:

```go
func FuzzDecode(f *testing.F) {
	f.Add([]byte("5:hello,"))
	f.Add([]byte("0:,"))
	f.Add([]byte("3:abc,1:d,"))
	f.Fuzz(func(t *testing.T, in []byte) {
		field, rest, err := Decode(in)
		if err != nil {
			return // rejecting input is fine; panicking is not
		}
		// Whatever Decode accepts, Encode must write back byte for byte.
		again := append(Encode(field), rest...)
		if !bytes.Equal(again, in) {
			t.Errorf("Decode(%q) = %q, %q; Encode gives back %q", in, field, rest, again)
		}
	})
}
```

It checks two properties at once. Any panic fails the target, so "never panics on any input" comes free. And whatever `Decode` accepts, `Encode` must reproduce exactly: a round trip, which is how you test a parser without writing down the right answer for every input.

Without `-fuzz`, `go test` runs the target once per seed and stops: a fuzz test is an ordinary test in CI. With `-fuzz`, the engine starts. Here is the first run, with four workers because the machine is shared (`-parallel` sets the number of worker processes and defaults to `GOMAXPROCS`, here 32):

```text
$ go test -fuzz=FuzzDecode -fuzztime=60s -parallel=4 .
fuzz: elapsed: 0s, gathering baseline coverage: 0/3 completed
fuzz: elapsed: 0s, gathering baseline coverage: 3/3 completed, now fuzzing with 4 workers
fuzz: elapsed: 0s, execs: 56 (3979/sec), new interesting: 0 (total: 3)
--- FAIL: FuzzDecode (0.01s)
    --- FAIL: FuzzDecode (0.00s)
        testing.go:2078: panic: runtime error: index out of range [0] with length 0
    (stack trace cut)
    Failing input written to testdata/fuzz/FuzzDecode/76b313744a0792b9
    To re-run:
    go test -run=FuzzDecode/76b313744a0792b9
FAIL
```

What the engine did, step by step:

1. **Baseline.** It ran the seeds with coverage instrumentation on and recorded which branches each one reached.
2. **Mutate.** Each worker takes an input from the corpus and changes a few bytes: removes, inserts, duplicates or overwrites a short range, flips bits, adds small numbers, writes boundary values such as 0, -1, 127 or 65535. Then it runs the target.
3. **Keep what is new.** An input that reaches a branch nothing reached before is "interesting": it joins the corpus (in `$GOCACHE/fuzz`) and later mutations start from it. That is what *coverage-guided* means: the engine climbs into the code one new branch at a time.
4. **Minimise.** When an input fails, the engine shrinks it while it still fails and writes the result to `testdata/fuzz/FuzzDecode/<hash>`:

```text
go test fuzz v1
[]byte("0:")
```

`0:` says the length is 0 and then the input ends: `n > len(body)` is `0 > 0`, false, so `body[0]` reads past the end. The fix is one character: the comma must fit too, so the test is `n >= len(body)`. Fixing it and fuzzing again, then fixing what that run found, gave a sequence worth seeing whole:

| Run | Found after | Minimised input | Bug |
|---|---|---|---|
| 1 | 0.01 s, 56 inputs | `0:` | Off by one: the comma's position is not checked against the length |
| 2 | 3.1 s, 157,134 inputs | `-1:` | `strconv.Atoi` accepts a sign; `body[-1]` panics |
| 3 | 0.04 s and 1.3 s on two runs | `00:,` | `Atoi` accepts `00`; `Encode` writes `0`: the round trip fails |
| 4 | nothing in 60 s, 9,580,778 inputs | | |

Three repeats of run 1 found `0:`, `5:00000` and `3:000`: the engine's choices are random, the class of bug is not. Run 3 is the interesting one: no panic, just a decoder that accepts two spellings of one value. In a wire format that is a real bug (two parsers that disagree about what `05` means are the root of HTTP request smuggling), and only the round-trip property could see it. The fixed length parser accepts exactly what `Encode` writes:

```go
// parseLen accepts only what Encode writes: one to nine decimal digits, no
// sign, no leading zero. strconv.Atoi also accepts "-1", "+5" and "05".
func parseLen(digits []byte) (int, error) {
	if len(digits) == 0 || len(digits) > 9 || (digits[0] == '0' && len(digits) > 1) {
		return 0, errLength
	}
	n := 0
	for _, c := range digits {
		if c < '0' || c > '9' {
			return 0, errLength
		}
		n = n*10 + int(c-'0')
	}
	return n, nil
}
```

### The corpus is a regression suite: commit it

The file in `testdata/fuzz/FuzzDecode/` is not a log. Every plain `go test` runs each file in that directory as a seed, so the input that crashed the decoder becomes a permanent regression test; the `testing` documentation says a failing input written there "serves as a seed input". Commit it with the fix. The generated corpus in `$GOCACHE/fuzz` is the engine's machine-local working memory, unbounded in size (the Go 1.18 release notes warn of several gigabytes; `go clean -fuzzcache` empties it), and never committed.

### Properties worth fuzzing

A fuzz target needs an oracle that does not know the answer. Four kinds pay:

- **Does not panic**, for anything that reads bytes from outside the process. The engine checks it for you.
- **Round trip**: `Decode(Encode(x)) == x`, or `Encode(Decode(x)) == x` for what `Decode` accepts. Serialisers, escapers, compressors.
- **Differential**: agree with a slow, obviously correct reference, such as the implementation being replaced.
- **Invariants**: a sort's output is sorted and a permutation of its input; a normaliser is idempotent.

### What fuzzing is bad at

The engine climbs branches, so it is weak where no branch shows it the way. Two targets on the fixed decoder, each failing on purpose at a condition, ran for 60 seconds:

- A field equal to the ten bytes `DROP TABLE`: not found in 11,445,877 inputs. A string comparison is one branch, and ten bytes are not guessed.
- A field longer than 4 KiB: not found in 9,056,430 inputs. Nine times in ten a range mutation touches at most eight bytes (the engine's source picks lengths that way), and a long field also needs a length prefix that agrees with it.

So fuzzing finds bugs at the edges of small inputs quickly (off-by-ones, unchecked lengths, signs, overflow, inconsistent parsing) and misses magic values, large inputs and long sequences of calls. It also costs: `-fuzz` takes one target in one package per run, uses every core you give it, and runs until stopped unless `-fuzztime` says otherwise. The first exercise is built on that gap: an encoder whose length field wraps above 65,535 bytes, which the fuzzer did not find in 60 seconds and one boundary case finds at once.

## Benchmarks that tell the truth

A benchmark is a function `BenchmarkXxx(b *testing.B)` in a `_test.go` file. Here is the one for `Render`, with three input sizes as sub-benchmarks:

```go
func BenchmarkRender(b *testing.B) {
	for _, n := range []int{10, 100, 1000} {
		b.Run(fmt.Sprintf("n=%d", n), func(b *testing.B) {
			s := samples(n)
			b.ReportAllocs()
			for b.Loop() {
				Render(s)
			}
		})
	}
}
```

```text
$ go test -run='^$' -bench=Render .
cpu: AMD Ryzen 9 9950X3D 16-Core Processor
BenchmarkRender/n=10-32         	  643560	      1709 ns/op	    4218 B/op	      19 allocs/op
BenchmarkRender/n=100-32        	   10000	    101481 ns/op	  401376 B/op	     199 allocs/op
BenchmarkRender/n=1000-32       	     100	  10491871 ns/op	40439356 B/op	    2000 allocs/op
```

The columns: the name with `-32` for `GOMAXPROCS`, the iterations the runner chose, then time, bytes and allocations per iteration (`b.ReportAllocs` turns on the last two for one benchmark, `-benchmem` for all). `-run='^$'` skips the tests. The sub-benchmarks earn their place at once: ten times the input costs 60 times the time and a hundred times the bytes. `Render` is quadratic, and a single size would have hidden it.

### `b.Loop`, and what was wrong with `b.N`

Until Go 1.24 every benchmark was written `for i := 0; i < b.N; i++`. The runner calls the function with `b.N = 1`, then larger values, until a run takes about one second (`-benchtime`). Two things go wrong with that shape, and Go 1.24's `b.Loop` fixes both; the release notes list them as its two advantages, and Junyang Shao's post ["More predictable benchmarking with testing.B.Loop"](https://go.dev/blog/testing-b-loop) (2025) shows them.

**The compiler deletes the work.** A small function is inlined, its result is unused, and the optimiser removes it. Here are the two shapes side by side, on a function that maps a latency to a histogram bucket:

```go
func BenchmarkBucketN(b *testing.B) {
	for i := 0; i < b.N; i++ {
		bucket(input)
	}
}

func BenchmarkBucketLoop(b *testing.B) {
	for b.Loop() {
		bucket(input)
	}
}
```

```text
BenchmarkBucketN-32       	1000000000	         0.1843 ns/op
BenchmarkBucketLoop-32    	1000000000	         0.5845 ns/op
```

A 5.7 GHz core runs one cycle in 0.175 ns. The `b.N` version measured an empty loop: one cycle per iteration of the counter. Inside a `b.Loop` loop the compiler keeps call arguments and results alive, so the work happens, and costs three times as much. This number was absurd enough to notice; when part of a larger benchmark is deleted, the number looks plausible. Go 1.26 removed a side effect of the 1.24 design: `b.Loop` no longer prevents inlining in the loop body, so the call is optimised as in real code but still not deleted.

**Setup is timed.** With `b.N` the whole function is timed, and the function runs once per `b.N` the runner tries. A benchmark that built 100,000 samples (7.5 to 10.4 ms) before a `b.N` loop logged `b.N=1`, `100`, `8683`, `28824`: the setup ran four times. Its result was off by setup ÷ b.N, here 8.8 ms ÷ 28,824 = 0.3 µs on 41 µs, under 1%; the error becomes a lie when an iteration is slow and `b.N` small. `b.ResetTimer` was the old cure. `b.Loop` resets the timer on its first call and stops it when it returns false, and the function runs once, so setup before the loop runs once and is never timed. Per-iteration setup (refilling a slice before each sort) still needs `b.StopTimer` and `b.StartTimer`.

The `testing` documentation now says new benchmarks "should prefer using B.Loop", and a function must use one style or the other, not both. `go vet`'s `tests` analyzer, run by `go test`, reports malformed benchmark and fuzz signatures, which otherwise silently do not run.

### How a benchmark lies

- **The work was optimised away**: sub-nanosecond results, or no change when the input grows. Use `b.Loop`.
- **The setup is timed**: the result moves with `-benchtime`. Use `b.Loop`.
- **The input is not production's**: `Render` with ten samples looked fine. Benchmark the sizes you serve, as sub-benchmarks.
- **One run**: the same code, ten runs on this machine, gave `n=100` results from 6,144 to 7,848 ns, a 28% spread. Use `-count=10` and `benchstat`.
- **A noisy machine**: the load average was 11 to 28 during these runs; on a laptop, the browser and thermal throttling do the same.
- **Parallel code at one setting**: `b.RunParallel` spreads iterations over goroutines, and `-cpu=1,4,16` reruns each benchmark at those `GOMAXPROCS` values, which is how you see a lock stop scaling.

## Comparing with `benchstat`

`benchstat` (`go install golang.org/x/perf/cmd/benchstat@latest`) compares sets of runs. Its documentation says what it computes: a median and a 95% confidence interval per benchmark, and for each A/B comparison the Mann-Whitney U-test (which assumes nothing about the shape of the distribution) at α = 0.05. It asks for at least 10 runs, ideally 20:

```text
$ go test -run='^$' -bench=Render -count=10 . > old.txt
$ # change Render, then
$ go test -run='^$' -bench=Render -count=10 . > new.txt
$ benchstat old.txt new.txt
```

Here is the comparison after the fix the profile below points at (the full output also has B/op and allocs/op tables in the same form):

```text
                 │    old.txt    │             builder.txt             │
                 │    sec/op     │   sec/op     vs base                │
Render/n=10-32     1724.5n ±  1%   994.5n ± 9%  -42.33% (p=0.000 n=10)
Render/n=100-32     89.19µ ±  3%   14.62µ ± 6%  -83.61% (p=0.000 n=10)
Render/n=1000-32   8778.7µ ± 24%   149.9µ ± 3%  -98.29% (p=0.000 n=10)
geomean             110.5µ         12.96µ       -88.27%
```

Each cell is a median and the half-width of its confidence interval: `8778.7µ ± 24%` says the old code's runs at `n=1000` were noisy enough that the true median could be a quarter higher or lower. `vs base` is the change and its p-value; `p=0.000` says a difference this large is very unlikely to be noise.

Now the honest part. This is the same code, built twice and benchmarked twice, ten runs each, minutes apart:

```text
                 │  grow.txt   │              grow2.txt               │
                 │   sec/op    │    sec/op     vs base                │
Render/n=10-32     823.2n ± 8%   789.5n ± 27%        ~ (p=0.853 n=10)
Render/n=100-32    7.067µ ± 8%   6.324µ ± 16%  -10.51% (p=0.037 n=10)
Render/n=1000-32   67.57µ ± 4%   67.49µ ± 10%        ~ (p=0.529 n=10)
geomean            7.325µ        6.959µ         -5.00%
```

`~` means no statistically significant difference, which is right. And for `n=100` it reports a 10.5% improvement at p = 0.037, from a change that does not exist. At α = 0.05 a comparison of identical code reports a difference about one time in twenty, so in a table of many benchmarks a false positive is expected, and on a shared machine the load shifts between batches. Three habits follow:

1. **Ten runs, not one.** One run of each version is a coin toss inside that 28% spread; on a noisy machine, take the documentation's 20.
2. **Interleave.** The `benchstat` documentation recommends alternating before and after runs so that a change in load hits both: build both test binaries (`go test -c -o old.test`) and alternate them, appending to the two files.
3. **Do not rerun until it is significant.** The same documentation warns against it, and the A/A run shows why. A small effect in one row of one run is a hypothesis; repeat it before you believe it.

## Profiling: where the time goes

A benchmark says how long; a profile says where. Go's profiles all come from the runtime, in one format (pprof's protocol buffer), read with one tool.

| Profile | What it samples | Turn it on | Read it for |
|---|---|---|---|
| CPU | The stack of each running goroutine, 100 times a second | `-cpuprofile`, `pprof.StartCPUProfile`, `/debug/pprof/profile?seconds=30` | Where on-CPU time goes |
| heap (`allocs`) | One allocation per 512 KiB allocated, on average, with its stack | `-memprofile`, `/debug/pprof/heap` | `inuse_*`: what is live now; `alloc_*`: everything allocated since start |
| block | Time goroutines spent waiting on channels, mutexes, `select` | `-blockprofile`, or `runtime.SetBlockProfileRate` | Where goroutines wait |
| mutex | Contended mutexes, charged to the holder's `Unlock` | `-mutexprofile`, or `runtime.SetMutexProfileFraction` | Which critical section made others wait |
| goroutine | Every goroutine's current stack | `/debug/pprof/goroutine` | Leaks and deadlocks ([goroutine lifetimes](/learn/go/concurrency/goroutine-lifetimes)) |

From a benchmark, the flags write the file: `go test -run='^$' -bench='Render/n=1000$' -cpuprofile cpu.out -memprofile mem.out`. From a running service, `net/http/pprof` serves the same profiles over HTTP; mount its handlers on a loopback-only listener of their own, as [configuration, logging and observability](/learn/go/services-in-go/configuration-logging-and-observability) shows, and point `go tool pprof` at the URL.

### A worked example: the profile points at one line

Here is `Render` as the opening wrote it:

```go
// Render returns samples as `name{labels} value` lines.
func Render(samples []Sample) string {
	out := ""
	for _, s := range samples {
		out += s.Name + "{" + s.Labels + "} " + strconv.FormatFloat(s.Value, 'g', -1, 64) + "\n"
	}
	return out
}
```

Its CPU profile with 1,000 samples, sorted by the time spent in each function itself (`flat`):

```text
$ go tool pprof -top render.test cpu.out
(header cut)
Duration: 1.19s, Total samples = 2.03s (169.92%)
      flat  flat%   sum%        cum   cum%
     0.61s 30.05% 30.05%      0.61s 30.05%  runtime.futex
     0.43s 21.18% 51.23%      0.43s 21.18%  runtime.memmove
     0.14s  6.90% 58.13%      0.14s  6.90%  runtime.madvise
     0.10s  4.93% 63.05%      0.10s  4.93%  runtime.tgkill
(8 more lines of runtime functions cut)
```

This is what a first profile of allocation-heavy code looks like, and it confuses everyone once. Total samples exceed the duration (170%) because the garbage collector's workers run on other cores in parallel. `runtime.futex` is those workers waking each other; `memmove` is copying bytes. None of it is your code. Sort by cumulative time instead (`-cum`), which charges each function with everything it called, and the owner appears:

```text
$ go tool pprof -top -cum render.test cpu.out
(header cut)
      flat  flat%   sum%        cum   cum%
         0     0%     0%      0.91s 44.83%  runtime.systemstack
         0     0%     0%      0.78s 38.42%  example.com/render.BenchmarkRender.func1
         0     0%     0%      0.78s 38.42%  example.com/render.Render
(2 lines of testing internals cut)
     0.01s  0.49%  0.49%      0.75s 36.95%  runtime.concatstrings
     0.61s 30.05% 30.54%      0.61s 30.05%  runtime.futex
(1 line cut)
         0     0% 30.54%      0.48s 23.65%  runtime.gcBgMarkWorker
```

`Render` spends almost all of its time in `concatstrings`, and the collector's mark workers are the rest of the bill. `list` shows the line:

```text
$ go tool pprof -list='render.Render$' render.test cpu.out
(two header lines cut)
         0      780ms (flat, cum) 38.42% of Total
         .          .     15:func Render(samples []Sample) string {
         .          .     16:	out := ""
         .          .     17:	for _, s := range samples {
         .      780ms     18:		out += s.Name + "{" + s.Labels + "} " + strconv.FormatFloat(s.Value, 'g', -1, 64) + "\n"
         .          .     19:	}
         .          .     20:	return out
         .          .     21:}
```

The heap profile says the same thing in bytes, and shows why it has two views. The same file, read with each sample index:

```text
$ go tool pprof -sample_index=alloc_space -top render.test mem.out
(header and testing internals cut)
Showing nodes accounting for 5.67GB, 99.81% of 5.68GB total
      flat  flat%   sum%        cum   cum%
    5.67GB 99.81% 99.81%     5.68GB 99.86%  example.com/render.Render
$ go tool pprof -sample_index=inuse_space -top render.test mem.out
(header and runtime internals cut)
Showing nodes accounting for 2578.09kB, 100% of 2578.09kB total
      flat  flat%   sum%        cum   cum%
 2066.08kB 80.14% 80.14%  2578.09kB   100%  runtime.mallocgc
```

`alloc_space` counts every byte allocated since the program started: 5.68 GB, all in `Render`. `inuse_space` counts what was live at the last collection: 2.5 MB, without `Render`. `Render` does not hold memory; it churns it. Each `+=` copies the whole string so far, so 1,000 lines of 75 bytes copy about 1,000 × 75 KB ÷ 2 ≈ 38 MB per call (the benchmark measured 40.4 MB): CPU in `memmove` and the collector, not a large heap. Read `inuse_space` to find who holds memory, `alloc_space` to find who feeds the collector.

Escape analysis is the profile's companion: the profile says which line allocates, and `go build -gcflags=-m` says why. On the original file it prints `./render.go:18:85: s.Name + "{" + s.Labels + "} " + ~r0 + "\n" escapes to heap`: the new string becomes `out`, which is returned. [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) reads this output in detail.

The fix the profile asked for is a `strings.Builder`, which appends into one growing buffer:

```go
// Render returns samples as `name{labels} value` lines.
func Render(samples []Sample) string {
	var b strings.Builder
	b.Grow(len(samples) * 64) // a guess at a typical line; Builder still grows if it is wrong
	var num [32]byte          // room for any float64 FormatFloat writes
	for _, s := range samples {
		b.WriteString(s.Name)
		b.WriteByte('{')
		b.WriteString(s.Labels)
		b.WriteString("} ")
		b.Write(strconv.AppendFloat(num[:0], s.Value, 'g', -1, 64))
		b.WriteByte('\n')
	}
	return b.String()
}
```

That is the end state of two rounds, one change each, measured each time:

| Version | `n=1000` time | B/op | allocs/op | What the next profile showed |
|---|---|---|---|---|
| `+=` in a loop | 8,779 µs ± 24% | 39,491 KiB | 1,999 | `concatstrings`, line 18 |
| `strings.Builder` | 149.9 µs ± 3% | 380 KiB | 1,020 | 1,000 strings from `FormatFloat`, and the buffer regrowing |
| `+ Grow`, `AppendFloat` into a stack array | 67.6 µs ± 4% | 152 KiB | 2 | Nothing of ours above 5%: stop |

The second step was worth another 55% (`benchstat`: −54.92%, p = 0.000). Going further means a different API (writing to an `io.Writer`), a design decision rather than a fix. The discipline is in the last column: measure, change one thing, measure again, and stop when the profile is flat, when no line of yours stands out.

`go tool pprof -http=127.0.0.1:8080 cpu.out` opens the same data in a browser, on the flame graph since Go 1.26 (the call graph is under View). Width is time: look for the widest plateau whose top is your code.

## The execution tracer: when the CPU profile is empty

A service's p99 latency is 250 ms, CPU use is low, and the CPU profile is empty. A CPU profile samples running goroutines, so it cannot see time spent waiting. Here is that situation in miniature: 200 concurrent requests for 100 keys share a cache whose slow load (a 2 ms call, simulated) runs while holding its mutex.

```go
// get returns the cached value for key, loading it on a miss. The load is
// slow (a network call, here a sleep) and happens while holding the lock.
func (c *cache) get(key string) string {
	c.mu.Lock()
	defer c.mu.Unlock()
	v, ok := c.data[key]
	if !ok {
		time.Sleep(2 * time.Millisecond)
		v = strings.ToUpper(key)
		c.data[key] = v
	}
	return v
}
```

Each request is instrumented with `runtime/trace`:

```go
// handle serves one request: a lookup, then some rendering.
func handle(ctx context.Context, c *cache, key string) string {
	ctx, task := trace.NewTask(ctx, "request")
	defer task.End()
	var v string
	trace.WithRegion(ctx, "lookup", func() { v = c.get(key) })
	var out string
	trace.WithRegion(ctx, "render", func() { out = strings.Repeat(v, 100) })
	return out
}
```

A *task* is one logical operation, possibly across goroutines; a *region* is a timed span within one goroutine. Running the test with both a CPU profile and a trace (`go test -run=TestBurst -cpuprofile=cpu.out -trace=trace.out`):

```text
Duration: 224.56ms, Total samples = 10ms ( 4.45%)
      flat  flat%   sum%        cum   cum%
      10ms   100%   100%       10ms   100%  internal/runtime/syscall/linux.Syscall6
```

One sample, in the scheduler's poller. The trace sees what the profile cannot. `go tool trace -pprof=sync trace.out` turns its synchronisation events into a profile of time spent blocked:

```text
$ go tool trace -pprof=sync trace.out > sync.pprof
$ go tool pprof -top sync.pprof
Type: delay
Showing nodes accounting for 32.92s, 100% of 32.92s total
      flat  flat%   sum%        cum   cum%
    32.27s 98.04% 98.04%     32.27s 98.04%  sync.(*Mutex).Lock
     0.42s  1.29% 99.32%      0.42s  1.29%  runtime.chanrecv1
(4 lines cut)
         0     0%   100%     32.27s 98.04%  example.com/burst.(*cache).get
```

32 seconds of goroutine time waiting for one lock, in a test that took 0.22 seconds. A rerun with `-blockprofile` and `-mutexprofile` agreed from both sides: the block profile put 29 s at `Lock` (the waiters), the mutex profile charged 29 s to `Unlock` in `cache.get` (the holder, which is the code to change). The trace's web UI (`go tool trace trace.out`) adds a timeline per processor and goroutine and a latency histogram per task and region: 129 of the 200 `request` tasks fell in the 158 to 251 ms bucket, `lookup` regions had the same distribution, and every `render` region took under 40 µs. That histogram is the p99 explained.

Reach for the tracer when the question is about time rather than work: latency with idle CPUs, goroutines waiting on each other, a goroutine runnable but not scheduled, garbage-collection pauses and assists on the timeline. Reach for the CPU profile when the CPU is busy. Scheduler and collector tuning belong to the module on performance and production.

Tracing a whole production process produces far too much data. Go 1.25 added the *flight recorder*, described in Carlos Amedee and Michael Knyszek's post ["Flight Recorder in Go 1.25"](https://go.dev/blog/flight-recorder) (2025): the runtime keeps the last few seconds of trace in a ring buffer in memory, and the program writes it out when something goes wrong.

```go
package main

import (
	"log"
	"os"
	"runtime/trace"
	"sync"
	"time"
)

// keepLastSeconds starts a flight recorder: the runtime keeps the most recent
// trace data in memory, and nothing is written until something asks.
func keepLastSeconds() *trace.FlightRecorder {
	fr := trace.NewFlightRecorder(trace.FlightRecorderConfig{
		MinAge:   5 * time.Second, // keep at least the last five seconds
		MaxBytes: 16 << 20,        // but no more than about 16 MiB
	})
	if err := fr.Start(); err != nil {
		log.Fatal(err)
	}
	return fr
}

var once sync.Once

// snapshot writes the window once, the first time a request is too slow.
func snapshot(fr *trace.FlightRecorder) {
	once.Do(func() {
		f, err := os.Create("slow.trace")
		if err != nil {
			log.Print(err)
			return
		}
		defer f.Close()
		if _, err := fr.WriteTo(f); err != nil {
			log.Print(err)
		}
	})
}

func main() {
	fr := keepLastSeconds()
	defer fr.Stop()
	for i := range 50 {
		start := time.Now()
		time.Sleep(time.Duration(i) * time.Millisecond) // stands in for a request
		if time.Since(start) > 40*time.Millisecond {
			snapshot(fr)
		}
	}
}
```

Run here, it wrote a 6.5 KB `slow.trace` that `go tool trace` opens like any other. `MaxBytes` takes precedence over `MinAge`, and the documentation calls both hints.

## Profile-guided optimisation, in one paragraph

PGO arrived as a preview in Go 1.20; the Go 1.21 release notes declared it ready for general use. Put a production CPU profile named `default.pgo` in the main package's directory and `go build` (`-pgo=auto` is the default) uses it: the compiler inlines more at hot call sites and devirtualises hot interface calls with a direct call to the most common concrete type. The 1.21 notes report most programs in a representative set gaining 2 to 7%; this lesson did not measure it. It is cheap, and needs one discipline: refresh the profile when code or traffic changes, or it optimises yesterday's hot path. It replaces none of the above; 5% is nothing beside the factor of 130 that two rounds of profiling gave `Render`.

## What the community settled on, and where it still argues

Settled, in the `testing` and `benchstat` documentation and the blog posts above: native fuzzing for parsers and decoders, crashers committed under `testdata/fuzz`; `b.Loop` for new benchmarks; ten or more runs and `benchstat` behind a performance claim; a profile before an optimisation; `net/http/pprof` in every service, never on a public port.

The arguments:

- **Where fuzzing runs.** Seed corpora run in every `go test`; running the engine is the question. One camp time-boxes it in CI (`-fuzztime=30s` per target per merge), another fuzzes continuously on dedicated machines, many teams fuzz only by hand. This course's position: fuzz by hand when you write or change a decoder until it is quiet for minutes, commit the corpus, and schedule a nightly job for code that parses untrusted input. Per-commit fuzzing on shared runners yields time-outs, not findings.
- **Benchmarks in CI.** Failing pull requests on benchmark regressions sounds right and mostly produces noise: CI runners are shared machines, and the A/A run shows what that does. Teams that do it well use dedicated hardware and track trends. Run benchmarks on demand and paste the `benchstat` table into the review.
- **Property-testing libraries.** The standard library's `testing/quick` is frozen; third-party libraries offer `hypothesis`-style generators for structured values (structs, sequences of operations) that native fuzzing, limited to bytes, strings and numbers, lacks. Use native fuzzing for byte-level code, and for state machines a seeded generator in an ordinary test (as the first exercise does) or one of those libraries.

## When to break the rule

- **Skip the benchmark** for code off the hot path, such as a configuration loader that runs once; the service's CPU profile says what is hot.
- **Skip `benchstat`** when the difference is two orders of magnitude, as with the first `Render` fix. Ten runs are for effects of a few percent.
- **Keep `b.N`** when the benchmark must use the iteration count itself, for example to pre-size a buffer of `b.N` items. `b.Loop` hides the count by design.
- **Do not fuzz** code with no input boundary: pure arithmetic with a closed set of inputs is better served by a table that covers the boundaries.

## How it fails in production

**A decoder crashes the process on one malformed message.** Symptom: a service restarts in a loop after a partner deploys, with `index out of range` in a parser. Diagnosis: the captured input minimises to a few bytes, like `0:` above. Fix: the bounds check, a fuzz target with a round-trip property, the crasher committed to `testdata/fuzz`, and a `recover` at the message-handling boundary so one bad message fails alone.

**An optimisation merged on a benchmark that measured nothing.** Symptom: a pull request claimed 40%; production latency did not move. Diagnosis: a `b.N` loop whose unused result let the compiler delete the newly inlined work, or one run each on a laptop. Fix: `b.Loop`, `-count=10`, `benchstat`, and a production profile showing the function was hot at all.

**The collector takes much of the CPU and the heap is small.** Symptom: high CPU, `gctrace` shows frequent cycles, `inuse_space` shows nothing large. Diagnosis: `alloc_space` puts one function at the top, like `Render`: churn, not retention. Fix: allocate less in that function (a builder, a reused buffer, `strings.Cut` instead of `strings.Split`), confirmed with `-benchmem` and `benchstat`.

**p99 latency is high and the CPU profile is empty.** Symptom: slow requests with idle cores. Diagnosis: the block or mutex profile, or a flight-recorder trace taken at the slow request, shows goroutines waiting on one lock or channel. Fix: move the slow call out of the critical section, then confirm with the trace's task histogram.

## What a reviewer flags

- **A parser or decoder with no fuzz target.** Fix: `FuzzXxx` with seeds from the table tests and a round-trip or reference property.
- **A crasher deleted after the fix.** Fix: commit `testdata/fuzz/FuzzXxx/<hash>` with the fix; it is the regression test.
- **`for i := 0; i < b.N; i++` in a new benchmark.** Fix: `for b.Loop()`.
- **Expensive setup inside the measured loop.** Fix: build it before `b.Loop`.
- **A performance claim from one run.** Fix: `-count=10` each, interleaved, and the `benchstat` table in the description.
- **A benchmark at one input size.** Fix: sub-benchmarks at the sizes production sees.
- **An optimisation with no profile behind it.** Fix: the profile line that motivated it, and the before-and-after table.
- **`import _ "net/http/pprof"` with a public listener.** Fix: a loopback-only mux, as the services module shows.

## Exercises

The exercise sandbox runs tests only: no fuzzing engine, no benchmarks, no profiles. So the exercises judge the code these tools would have led you to. The first holds the fuzzer's minimised crashers as ordinary cases, plus the fuzz property over inputs from a seeded generator. The second turns a heap profile's finding into a budget checked with `testing.AllocsPerRun`, which counts allocations exactly, in the sandbox too.

```exercise
id: frame-decoder
title: "Fix it: a frame decoder the fuzzer broke in under a second"
prompt: |
  `Encode` writes frames as a two-byte big-endian length followed by the
  bytes; `Decode` splits them back. The hand-written cases passed. Then
  `go test -fuzz` found an input that crashes `Decode` in under a second,
  and after a fix for that, a second one, also in under a second; both are
  in the test file as ordinary cases. A third bug the fuzzer did not find
  in 60 seconds (9.1 million inputs): `Encode` writes a 65,536-byte frame
  as length 0, silently, and the receiver reads garbage.

  Fix both functions. `Decode` must return an error, never panic, for any
  input `Encode` could not have written, and accept everything it could.
  `Encode` must return an error for a frame whose length does not fit in
  two bytes. Check the lengths before you slice: recovering from the panic
  hides the bug instead of fixing it, so this exercise forbids `recover`.

  Done when the tests pass. The last two tests are the fuzz target's
  round-trip property, run over a few hundred inputs from a seeded
  generator, so a failure names the input.
languages: [go]
starter:
  go: |
    package exercise

    import "encoding/binary"

    // Encode writes each frame as a two-byte big-endian length followed by the
    // frame's bytes.
    func Encode(frames [][]byte) ([]byte, error) {
    	var out []byte
    	for _, f := range frames {
    		out = binary.BigEndian.AppendUint16(out, uint16(len(f)))
    		out = append(out, f...)
    	}
    	return out, nil
    }

    // Decode splits b back into the frames Encode wrote. The frames share
    // memory with b.
    func Decode(b []byte) ([][]byte, error) {
    	var frames [][]byte
    	for len(b) > 0 {
    		n := int(binary.BigEndian.Uint16(b))
    		b = b[2:]
    		frames = append(frames, b[:n])
    		b = b[n:]
    	}
    	return frames, nil
    }
test_file:
  go: |
    package exercise

    import (
    	"bytes"
    	"math/rand/v2"
    	"testing"
    )

    // decode calls Decode and turns a panic into a test failure that names the input.
    func decode(t *testing.T, in []byte) (frames [][]byte, err error) {
    	t.Helper()
    	defer func() {
    		if r := recover(); r != nil {
    			t.Fatalf("Decode(%q) panicked: %v; want an error", in, r)
    		}
    	}()
    	return Decode(in)
    }

    func TestDecodesWhatEncodeWrote(t *testing.T) {
    	in := [][]byte{[]byte("hello"), {}, []byte("world")}
    	enc, err := Encode(in)
    	if err != nil {
    		t.Fatalf("Encode: %v", err)
    	}
    	if want := "\x00\x05hello\x00\x00\x00\x05world"; string(enc) != want {
    		t.Errorf("Encode = %q, want %q", enc, want)
    	}
    	got, err := decode(t, enc)
    	if err != nil || len(got) != 3 || string(got[0]) != "hello" || len(got[1]) != 0 || string(got[2]) != "world" {
    		t.Errorf("Decode(%q) = %q, %v; want [hello  world], nil", enc, got, err)
    	}
    }

    // The first two inputs are what `go test -fuzz=FuzzDecode` found and
    // minimised, one after the other, each in under a second. The last two are
    // the same bugs one frame later.
    func TestRejectsTheFuzzersCrashers(t *testing.T) {
    	for _, in := range []string{
    		"0",                   // a length header cut off after one byte
    		"00",                  // a header announcing 12336 bytes, and no bytes
    		"\x00\x01a\x00",       // a good frame, then half a header
    		"\x00\x01a\x00\x05hi", // a good frame, then one cut off in the middle
    	} {
    		if frames, err := decode(t, []byte(in)); err == nil {
    			t.Errorf("Decode(%q) = %q, nil; want an error", in, frames)
    		}
    	}
    }

    func TestEncodeRejectsAFrameThatDoesNotFit(t *testing.T) {
    	if _, err := Encode([][]byte{make([]byte, 65536)}); err == nil {
    		t.Error("Encode of a 65536-byte frame succeeded; want an error, since its length does not fit in two bytes")
    	}
    	enc, err := Encode([][]byte{make([]byte, 65535)})
    	if err != nil {
    		t.Fatalf("Encode of a 65535-byte frame: %v; want success, it is the largest that fits", err)
    	}
    	if got, err := decode(t, enc); err != nil || len(got) != 1 || len(got[0]) != 65535 {
    		t.Errorf("round trip of a 65535-byte frame: %d frames, err %v; want 1 frame of 65535 bytes", len(got), err)
    	}
    }

    // genFrames returns a deterministic batch of frames: up to eight, with
    // lengths drawn from the boundaries (0, 1, 255, 256, 65535) and from 0..300.
    func genFrames(r *rand.Rand) [][]byte {
    	sizes := []int{0, 1, 255, 256, 65535}
    	frames := make([][]byte, r.IntN(9))
    	for i := range frames {
    		n := r.IntN(301)
    		if r.IntN(4) == 0 {
    			n = sizes[r.IntN(len(sizes))]
    		}
    		f := make([]byte, n)
    		for j := range f {
    			f[j] = byte(r.Uint32())
    		}
    		frames[i] = f
    	}
    	return frames
    }

    func TestRoundTripsGeneratedFrames(t *testing.T) {
    	r := rand.New(rand.NewPCG(1, 2))
    	for i := range 300 {
    		frames := genFrames(r)
    		enc, err := Encode(frames)
    		if err != nil {
    			t.Fatalf("case %d: Encode: %v", i, err)
    		}
    		got, err := decode(t, enc)
    		if err != nil {
    			t.Fatalf("case %d: Decode(Encode(frames)): %v", i, err)
    		}
    		if !sameFrames(got, frames) {
    			t.Fatalf("case %d: Decode(Encode(frames)) gave %d frames, want %d identical frames", i, len(got), len(frames))
    		}
    	}
    }

    func sameFrames(a, b [][]byte) bool {
    	if len(a) != len(b) {
    		return false
    	}
    	for i := range a {
    		if !bytes.Equal(a[i], b[i]) {
    			return false
    		}
    	}
    	return true
    }

    // The property the fuzz target checks, over 500 short random inputs: Decode
    // never panics, and whatever it accepts, Encode writes back byte for byte.
    func TestDecodeAcceptsOnlyWhatEncodeWrites(t *testing.T) {
    	r := rand.New(rand.NewPCG(3, 4))
    	for range 500 {
    		in := make([]byte, r.IntN(12))
    		for j := range in {
    			in[j] = byte(r.IntN(4)) // small bytes make short, plausible lengths
    		}
    		frames, err := decode(t, in)
    		if err != nil {
    			continue
    		}
    		again, err := Encode(frames)
    		if err != nil || !bytes.Equal(again, in) {
    			t.Fatalf("Decode(%q) = %q, nil; Encode gives back %q, %v", in, frames, again, err)
    		}
    	}
    }

    func TestEmptyInputIsNoFrames(t *testing.T) {
    	if got, err := decode(t, nil); err != nil || len(got) != 0 {
    		t.Errorf("Decode(nil) = %q, %v; want no frames, nil", got, err)
    	}
    	if got, err := Encode(nil); err != nil || len(got) != 0 {
    		t.Errorf("Encode(nil) = %q, %v; want no bytes, nil", got, err)
    	}
    }
forbid:
  - pattern: '\brecover\s*\('
    message: "A recover turns the panic into an error but leaves the unchecked length in place. Check that the bytes are there before you slice."
hints:
  - "Each crasher is a slice expression with nothing behind it. What must be true of `len(b)` before `binary.BigEndian.Uint16(b)`, and before `b[:n]`?"
  - "The largest length two bytes can hold is `math.MaxUint16`. `uint16(len(f))` does not fail above it; it wraps."
  - "Keep the round trip in mind: a 65,535-byte frame must still encode and decode."
```

```exercise
id: log-summary-allocations
title: "Fix it: one allocation for every log line"
prompt: |
  `Summarize` counts the responses in a batch of access-log lines by status
  class. It is correct, and the heap profile of the service that calls it
  puts it at the top of `alloc_space`: `strings.Split` builds a new slice
  for every line. Measured with a benchmark of 1,000 lines, that is 1,000
  allocations and 62.5 KiB per call; an allocation-free version took 59%
  less time (45.8 to 18.8 µs, `benchstat` over ten runs each).

  Make `Summarize` allocate nothing, however many lines it reads, without
  changing what it counts. A line is four fields separated by single
  spaces, so you never need the fields as a slice: take them off the front
  of the string one at a time. The test checks the budget with
  `testing.AllocsPerRun`, and this exercise forbids `strings.Split`,
  `SplitN`, `SplitAfter`, `SplitAfterN`, `Fields` and `FieldsFunc`, which
  all return a new slice.

  Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"strconv"
    	"strings"
    )

    // Summary counts the responses in a batch of access-log lines.
    type Summary struct {
    	ByClass   [6]int // ByClass[2] counts 2xx responses, ByClass[5] 5xx; index 0 is unused
    	Bytes     int    // total response bytes of the well-formed lines
    	Malformed int    // lines that are not "METHOD PATH STATUS BYTES"
    }

    // Summarize reads lines of the form "GET /items 200 1532": four fields
    // separated by single spaces, a status from 100 to 599 and a byte count
    // of zero or more. Any other line is counted as malformed.
    func Summarize(lines []string) Summary {
    	var s Summary
    	for _, line := range lines {
    		fields := strings.Split(line, " ")
    		if len(fields) != 4 || fields[0] == "" || fields[1] == "" {
    			s.Malformed++
    			continue
    		}
    		status, err := strconv.Atoi(fields[2])
    		if err != nil || status < 100 || status > 599 {
    			s.Malformed++
    			continue
    		}
    		size, err := strconv.Atoi(fields[3])
    		if err != nil || size < 0 {
    			s.Malformed++
    			continue
    		}
    		s.ByClass[status/100]++
    		s.Bytes += size
    	}
    	return s
    }
test_file:
  go: |
    package exercise

    import (
    	"fmt"
    	"testing"
    )

    func TestCountsByStatusClassAndBytes(t *testing.T) {
    	got := Summarize([]string{
    		"GET /items 200 1532",
    		"POST /items 201 87",
    		"GET /old 301 0",
    		"GET /missing 404 312",
    		"GET /items/7 500 41",
    		"GET /items 200 1000",
    	})
    	want := Summary{ByClass: [6]int{0, 0, 3, 1, 1, 1}, Bytes: 2972}
    	if got != want {
    		t.Errorf("Summarize = %+v, want %+v", got, want)
    	}
    }

    func TestCountsMalformedLines(t *testing.T) {
    	for _, line := range []string{
    		"",
    		"GET /items 200",          // three fields
    		"GET /items 200 15 extra", // five fields
    		"GET  /items 200 15",      // two spaces make an empty field
    		"GET /items OK 15",        // status is not a number
    		"GET /items 700 15",       // status out of range
    		"GET /items 99 15",        // status out of range
    		"GET /items 200 -1",       // negative size
    		"GET /items 200 1.5",      // size is not an integer
    		" /items 200 15",          // empty method
    	} {
    		got := Summarize([]string{line, "GET / 200 10"})
    		want := Summary{ByClass: [6]int{0, 0, 1, 0, 0, 0}, Bytes: 10, Malformed: 1}
    		if got != want {
    			t.Errorf("Summarize([%q, a good line]) = %+v, want %+v", line, got, want)
    		}
    	}
    }

    func TestEmptyBatch(t *testing.T) {
    	if got := Summarize(nil); got != (Summary{}) {
    		t.Errorf("Summarize(nil) = %+v, want the zero Summary", got)
    	}
    }

    // batch returns n well-formed lines, the shape a real access log has.
    func batch(n int) []string {
    	codes := []int{200, 200, 200, 201, 304, 404, 500}
    	lines := make([]string, n)
    	for i := range lines {
    		lines[i] = fmt.Sprintf("GET /api/v1/items/%d %d %d", i, codes[i%len(codes)], 100+i)
    	}
    	return lines
    }

    func TestSummarizesALargeBatch(t *testing.T) {
    	got := Summarize(batch(1000))
    	if got.ByClass[2] != 572 || got.ByClass[3] != 143 || got.ByClass[4] != 143 || got.ByClass[5] != 142 || got.Malformed != 0 {
    		t.Errorf("Summarize(batch(1000)) = %+v; want 572 2xx, 143 3xx, 143 4xx, 142 5xx, none malformed", got)
    	}
    	if want := 1000*100 + 999*1000/2; got.Bytes != want {
    		t.Errorf("Summarize(batch(1000)).Bytes = %d, want %d", got.Bytes, want)
    	}
    }

    // The heap profile of the service that calls Summarize showed it at the top
    // of alloc_space. The budget is no allocation at all, however many lines.
    func TestAllocatesNothingPerLine(t *testing.T) {
    	lines := batch(1000)
    	allocs := testing.AllocsPerRun(20, func() { Summarize(lines) })
    	if allocs != 0 {
    		t.Errorf("Summarize of 1000 well-formed lines made %v allocations per call; want 0", allocs)
    	}
    }
forbid:
  - pattern: '\bstrings\.(Split|SplitN|SplitAfter|SplitAfterN|Fields|FieldsFunc)\('
    message: "This returns a new slice on every call, which is the allocation the profile found. Take the fields off the front of the line instead."
hints:
  - "`strings.Cut(s, \" \")` returns the text before the first space, the text after it, and whether there was one. Its results are substrings of `s`: no allocation."
  - "Three cuts give you four fields. The fourth must not contain another space, or the line has five fields."
  - "`strconv.Atoi` on a substring does not allocate when it succeeds."
```

## Try it locally

Make a module with this lesson's first `Decode` and an `Encode` in `netstring.go`:

```go
// Encode returns field as a netstring.
func Encode(field []byte) []byte {
	out := strconv.AppendInt(nil, int64(len(field)), 10)
	out = append(out, ':')
	out = append(out, field...)
	return append(out, ',')
}
```

and `FuzzDecode` in `netstring_test.go`, then:

```text
$ go test .
ok  	example.com/netstring	0.002s
$ go test -fuzz=FuzzDecode -fuzztime=60s -parallel=4 .
```

Expect an `index out of range` panic within a second, an input such as `0:` or `3:000` in `testdata/fuzz/FuzzDecode/`, and plain `go test .` failing until you fix the bound. Then expect `-1:`, then a round-trip failure on `00:,`; with `parseLen` in place, 60 seconds end in `PASS` after millions of inputs.

For `Render`, put the original version in `render.go` and `BenchmarkRender` in `render_test.go` with this input generator:

```go
// samples builds n samples that look like an HTTP server's counters.
func samples(n int) []Sample {
	codes := []string{"200", "201", "204", "301", "404", "500"}
	out := make([]Sample, n)
	for i := range out {
		out[i] = Sample{
			Name:   "http_requests_total",
			Labels: fmt.Sprintf(`method="GET",route="/api/v1/items/%d",code="%s"`, i%50, codes[i%len(codes)]),
			Value:  float64(i * 37),
		}
	}
	return out
}
```

Then:

```text
$ go install golang.org/x/perf/cmd/benchstat@latest
$ go test -run='^$' -bench=Render -count=10 . > old.txt
$ go test -run='^$' -bench='Render/n=1000$' -cpuprofile cpu.out -memprofile mem.out .
$ go tool pprof -top -cum render.test cpu.out
$ go tool pprof -list='render.Render$' render.test cpu.out
$ go tool pprof -sample_index=alloc_space -top render.test mem.out
$ go tool pprof -http=127.0.0.1:8080 cpu.out
```

Expect `Render` and `runtime.concatstrings` near the top of `-cum`, nearly all of `Render`'s time on the `+=` line, and about 99% of several gigabytes of allocation in `Render`. Apply the fix, write `new.txt` the same way, and expect `benchstat old.txt new.txt` to show more than 90% off at `n=1000`. Then compare the new version with itself and look for `~`, and for the occasional row that is not.

For the tracer, put `cache`, `get` and `handle` in `burst.go` and this test in `burst_test.go`:

```go
// TestBurst sends 200 requests for 100 distinct keys at once.
func TestBurst(t *testing.T) {
	c := &cache{data: map[string]string{}}
	start := time.Now()
	var wg sync.WaitGroup
	for i := range 200 {
		wg.Go(func() { handle(context.Background(), c, fmt.Sprint("key-", i%100)) })
	}
	wg.Wait()
	t.Logf("200 requests took %v", time.Since(start))
}
```

Then:

```text
$ go test -run=TestBurst -trace=trace.out -blockprofile=block.out -mutexprofile=mutex.out .
$ go tool trace -pprof=sync trace.out > sync.pprof && go tool pprof -top sync.pprof
$ go tool pprof -top burst.test mutex.out
$ go tool trace trace.out
```

Expect tens of seconds blocked in `sync.(*Mutex).Lock` under `cache.get`, the mutex profile charging `Unlock`, and on the trace UI's tasks page most `request` tasks between 100 and 250 ms.

## Senior signals

- You fuzz every decoder of untrusted bytes with a round-trip or reference property, commit the crashers, and cover what the fuzzer cannot reach (magic values, large inputs) with boundary cases.
- You write benchmarks with `b.Loop`, at production input sizes, and you can say why a sub-nanosecond result means the compiler deleted the work.
- You make no performance claim without ten runs each and a `benchstat` table, and you know a single significant row in an A/A comparison is noise.
- You read `-cum` before `flat`, `alloc_space` for churn, `inuse_space` for retention, and `-gcflags=-m` for why.
- You open the tracer or the block and mutex profiles when latency is high and the CPU idle, and keep a flight recorder where slow requests are rare and costly.
- You stop optimising when the profile is flat.

## Check yourself

```quiz
- q: |-
    On a 5.7 GHz CPU this benchmark reports `0.1843 ns/op`. What does that tell you?

    ```go
    func BenchmarkBucketN(b *testing.B) {
    	for i := 0; i < b.N; i++ {
    		bucket(input)
    	}
    }
    ```
  options: ["The compiler removed the call, so the loop measured nothing", "`bucket` costs one cycle, since `bits.Len64` is a single instruction", "`b.N` was too small; rerun with `-benchtime=10s`", "The timer is too coarse for a function this short"]
  answer: 0
  explanation: >-
    One cycle at 5.7 GHz is 0.175 ns, so 0.18 ns per iteration is the loop counter alone. bucket was inlined and its result unused, so the optimiser deleted it. Written with b.Loop, which keeps arguments and results alive, the same benchmark measured 0.58 ns. The timer is not the issue (the runner times a billion iterations as one interval), and a longer run would measure the same empty loop more precisely.
- q: |-
    A reviewer reads this benchmark for `Lookup`. What do they ask for?

    ```go
    func BenchmarkLookup(b *testing.B) {
    	for b.Loop() {
    		idx := BuildIndex(loadFixture())
    		idx.Lookup("go")
    	}
    }
    ```
  options: ["Build the index once before the loop, so only `Lookup` is timed", "Store `Lookup`'s result in a package variable, so it is not deleted", "Add `b.ReportAllocs`, so the allocations show in the output", "Replace `b.Loop` with a `b.N` loop and call `b.ResetTimer`"]
  answer: 0
  explanation: >-
    Everything inside the b.Loop loop is timed, so this measures building an index from a fixture plus one map lookup, and the build dominates. b.Loop excludes setup that runs before the loop, which is where BuildIndex belongs. Going back to b.N reintroduces the dead-code problem, ReportAllocs would report the build's allocations, and inside b.Loop results are already kept alive.
- q: |-
    Two versions of a function, ten runs each. What should you conclude from this row?

    ```text
    Render/n=1000-32   67.57µ ± 4%   67.49µ ± 10%        ~ (p=0.529 n=10)
    ```
  options: ["Ten runs were too few for benchstat to compute a result", "The second version is slightly faster, by 0.1%", "The two versions perform identically", "No difference was detected at this level of noise"]
  answer: 3
  explanation: >-
    The tilde means the Mann-Whitney test found no statistically significant difference at alpha 0.05. That is not proof of equality: with intervals of 4% and 10%, a real difference of a few percent could hide in the noise. Reading 0.1% off the medians ignores the intervals, and ten runs is what benchstat asks for; it computed a result, which is the p-value.
- q: >-
    A fuzz run fails and writes testdata/fuzz/FuzzDecode/96915cc0d8206a13. You fix the bug and the fuzz run is clean. What do you do with that file?
  options: ["Delete it, because the bug it found is fixed", "Commit it with the fix, so every `go test` runs it again", "Move it to `$GOCACHE/fuzz` with the rest of the corpus", "Add `testdata/fuzz` to `.gitignore`, as generated output"]
  answer: 1
  explanation: >-
    Every file under testdata/fuzz/FuzzDecode is a seed: a plain go test with no flags runs the target on it, so the crasher becomes a permanent regression test for the fix. The cache directory is the engine's machine-local working corpus and is never committed; deleting the file throws away the one input known to break this code.
- q: >-
    A heap profile of a busy service shows one function at 99% of alloc_space and absent from inuse_space. The pods are not short of memory. What is that function costing?
  options: ["Memory: it holds most of the live heap", "Latency only, from stop-the-world pauses", "CPU: the collector must reclaim all it allocates", "Nothing: what is not live costs nothing"]
  answer: 2
  explanation: >-
    alloc_space counts every byte allocated since start; inuse_space counts what was live at the last collection. A function at the top of one and absent from the other produces garbage quickly: the cost is allocation and collection work, CPU in mallocgc, memmove and the mark workers, as with Render's 5.68 GB of allocation and 2.5 MB live. It does not hold memory, and Go's collector is concurrent, so its pauses are short; the cost is throughput.
- q: >-
    Requests take 250 ms at p99, the service uses 5% CPU, and a 30-second CPU profile has almost no samples in your code. Which tool should you open next?
  options: ["A benchmark of the handler with `-count=10`", "A longer CPU profile, so more samples land in your code", "The heap profile with `-sample_index=inuse_space`", "The execution tracer, or the block and mutex profiles"]
  answer: 3
  explanation: >-
    A CPU profile samples running goroutines, so time spent waiting on a lock, a channel or the scheduler is invisible to it, however long it runs. The block and mutex profiles show where goroutines wait and who made them wait, and the tracer shows it on a timeline with per-task latency. In the lesson's example the CPU profile had one sample while the trace found 32 seconds blocked on one mutex.
```
