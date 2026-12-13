---
slug: configuration-logging-and-observability
title: "Configuration, logging and observability: one Config, slog, metrics, traces and pprof"
description: "How a Go service is configured and observed, measured: one typed Config parsed and validated at start-up, secrets that redact on every printing path, log/slog handlers, levels and context-aware attributes with their cost, Prometheus metrics labelled by route pattern, OpenTelemetry traces joined to logs, pprof on its own listener, and health checks that check the right things."
minutes: 55
difficulty: medium
tags: [go, golang, configuration, slog, logging, prometheus, metrics, opentelemetry, tracing, pprof, health-checks, observability]
---
A Python service gets its configuration from a settings module, its logs from `logging` with an f-string, and its metrics from a decorator:

```python
# settings.py: evaluated on import
DATABASE_URL = os.environ["DATABASE_URL"]
DB_TIMEOUT = int(os.environ.get("DB_TIMEOUT_MS", "500")) / 1000

# views.py
@metrics.timed("orders.get")
def get_order(request, order_id):
    logger.info(f"loading order {order_id} for {request.user} from {settings.DATABASE_URL}")
```

Transliterated in the first month of Go, it becomes this. It compiles, it serves requests, and each line looks like something from a tutorial:

```go
var requests = promauto.NewCounterVec(prometheus.CounterOpts{
	Name: "requests",
}, []string{"path"})

func getOrder(w http.ResponseWriter, r *http.Request) {
	requests.WithLabelValues(r.URL.Path).Inc()
	ms, _ := strconv.Atoi(os.Getenv("DB_TIMEOUT_MS"))
	ctx, cancel := context.WithTimeout(r.Context(), time.Duration(ms)*time.Millisecond)
	defer cancel()
	log.Printf("loading order %s for %s from %s", r.PathValue("id"), r.Header.Get("X-User"), os.Getenv("DATABASE_URL"))
```

with `import _ "net/http/pprof"` at the top and `http.ListenAndServe(":"+os.Getenv("PORT"), nil)` at the bottom. A reviewer leaves five comments, and each is a production incident someone has had:

1. **`DB_TIMEOUT_MS` unset is not an error.** `Atoi("")` fails, the `_` drops the failure, the timeout is zero, and a context with a zero timeout is already expired: every query fails with `context deadline exceeded`, starting with the first request after the deploy, not at start-up.
2. **`PORT` unset is not an error either.** The address becomes `":"`, and the `net.Listen` documentation says an empty port means "a port number is automatically chosen". The process starts, listens on a random port, and the health checks time out.
3. **The log line contains the database password**, in a format no query can filter on.
4. **The counter is labelled with the raw path**, so every order ID creates a time series. Measured below: a thousand orders and a thousand scanner probes made 2,000 series where the route pattern makes 26.
5. **The pprof import registers profiling handlers on `http.DefaultServeMux`**, which is the mux this server serves to the internet ([packages and naming](/learn/go/the-go-way/packages-and-naming) shows the handlers appearing).

This lesson rebuilds that service the way Go teams run it. The concepts behind the three signals (why logs are structured, how cardinality multiplies, what a `traceparent` carries, head versus tail sampling) are in [Observability in code](/learn/senior-craft/software-craft/observability-in-code); this lesson is the Go side and does not repeat them. It builds on [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials) and on the handlers and middleware of [net/http done right](/learn/go/services-in-go/net-http-done-right); the Rust track's lesson on observability with `tracing` covers the same ground in Rust. Every number was measured with Go 1.27.1 on a 32-thread Ryzen 9 9950X3D under WSL2.

## One `Config`, parsed once, at the edge

The Python settings module got two things right that the port lost: one place, read once, so a missing variable fails at import. It also got one thing wrong that the port kept: it reads the process's environment directly, so a test must mutate the process to vary it. The Go shape keeps what it got right and fixes what it got wrong:

```go
// Config is everything that varies between deploys, parsed and checked once.
type Config struct {
	Addr            string        // -addr, ADDR
	AdminAddr       string        // -admin-addr, ADMIN_ADDR
	DatabaseURL     Secret        // DATABASE_URL (required; holds a password)
	LogLevel        slog.Level    // -log-level, LOG_LEVEL
	ShutdownTimeout time.Duration // SHUTDOWN_TIMEOUT
	OTLPEndpoint    string        // OTEL_EXPORTER_OTLP_ENDPOINT (optional)
}

// Load builds the configuration from defaults, then the environment, then
// command-line flags, and reports every problem at once, each naming its source.
func Load(args []string, getenv func(string) string) (Config, error) {
```

`main` calls `Load(os.Args[1:], os.Getenv)` before it builds anything else, and exits if it fails. Three decisions are in that signature.

**The environment is a parameter.** `getenv` is `os.Getenv` in production and a map lookup in a test, so a test of "a missing `DATABASE_URL` is an error" is one line and runs in parallel. A function that calls `os.Getenv` itself needs `t.Setenv`, which mutates the process and refuses to run in a parallel test. The same goes for `args`: `flag.NewFlagSet` with `ContinueOnError` returns an error instead of calling `os.Exit`, so flags are testable too.

**Every value is parsed and range-checked, and every problem is reported**, naming the variable and the value:

```go
	if v := getenv("SHUTDOWN_TIMEOUT"); v != "" {
		d, err := time.ParseDuration(v)
		if err != nil || d <= 0 {
			errs = append(errs, fmt.Errorf("SHUTDOWN_TIMEOUT=%q: want a positive duration such as 20s", v))
		} else {
			cfg.ShutdownTimeout = d
		}
	}
```

and `errors.Join(errs...)` at the end returns `nil` when there were none. A deploy with three mistakes fails in one attempt, not three:

```text
$ env -i LOG_LEVEL=verbose SHUTDOWN_TIMEOUT=20 ./config
orders: invalid configuration:
LOG_LEVEL="verbose": want debug, info, warn or error
SHUTDOWN_TIMEOUT="20": want a positive duration such as 20s
DATABASE_URL is required
$ echo $?
2
```

On Kubernetes that is a pod in `CrashLoopBackOff` whose log says what to fix, while the old replicas keep serving: the rollout stops before the bad version takes traffic. The twelve-factor app's ["Config"](https://12factor.net/config) chapter (Adam Wiggins) supplies the rest of the habit: configuration is "everything that is likely to vary between deploys", it lives in the environment rather than in code, and the litmus test is whether the codebase could be published without leaking a credential.

**Flags win over the environment, and both over defaults.** The flag set is built after the environment has been read, with each flag's default set to the value so far, so the precedence falls out of the order of the code:

```go
	// Flags win over the environment: each flag's default is the value so far.
	fs := flag.NewFlagSet("orders", flag.ContinueOnError)
	fs.StringVar(&cfg.Addr, "addr", cfg.Addr, "public listen address (env ADDR)")
	fs.StringVar(&cfg.AdminAddr, "admin-addr", cfg.AdminAddr, "metrics and health listen address (env ADMIN_ADDR)")
	fs.TextVar(&cfg.LogLevel, "log-level", cfg.LogLevel, "debug, info, warn or error (env LOG_LEVEL)")
```

`fs.TextVar` (Go 1.19) accepts any type with `UnmarshalText`, which `slog.Level` has, so `-log-level=debug` needs no parsing code. Google's style decisions, "Flags", add the library rule: flags are defined only in `package main`, and a general-purpose package is configured through its Go API, never by declaring flags that appear when it is imported. (They also ask for snake_case flag names, which is Google's convention; the `go` command runs words together, as in `-coverprofile`.)

After `Load`, each constructor receives the fields it needs (the store takes the database URL, not the `Config`). There is no package-level `var cfg Config`, for the reasons Google's best practices, "Global state", list: tests that interact through it, and an initialisation order nobody wrote down. The next lesson, [structure and dependency injection](/learn/go/services-in-go/structure-and-dependency-injection), builds `main` around this.

### Secrets redact themselves, on every path

A secret is a type, not a convention. The obvious version is a string type with a `String` method, and it leaks. A `DB` struct whose `Password` field has `String() string { return "[REDACTED]" }`, printed four ways:

```go
func main() {
	db := DB{User: "orders", Password: "hunter2"}
	fmt.Printf("%%v  %v\n", db)
	fmt.Printf("%%#v %#v\n", db)
	slog.New(slog.NewTextHandler(os.Stdout, nil)).Info("connecting", "db", db)
	slog.New(slog.NewJSONHandler(os.Stdout, nil)).Info("connecting", "db", db)
}
```

```text
%v  {orders [REDACTED]}
%#v main.DB{User:"orders", Password:"hunter2"}
time=2026-12-13T01:00:11.168-08:00 level=INFO msg=connecting db="{User:orders Password:[REDACTED]}"
{"time":"2026-12-13T01:00:11.169032157-08:00","level":"INFO","msg":"connecting","db":{"User":"orders","Password":"hunter2"}}
```

Each printer asks a different method. `fmt` calls `String` for `%v` and `%s` (on struct fields too), but `GoString` for `%#v`. slog's text handler formats a struct with `fmt`, so it redacted. The JSON handler hands a struct to `encoding/json`, which never calls `String` and never looks for `LogValue` below the top level; it calls `MarshalJSON`. JSON is the handler production uses, so the one test a developer runs locally (text) passes and the production log leaks. The complete type answers all four:

```go
// Secret is a string that does not print itself, whichever way it is printed.
type Secret string

func (Secret) String() string               { return "[REDACTED]" } // fmt %v, %s
func (Secret) GoString() string             { return "[REDACTED]" } // fmt %#v
func (Secret) LogValue() slog.Value         { return slog.StringValue("[REDACTED]") }
func (Secret) MarshalJSON() ([]byte, error) { return []byte(`"[REDACTED]"`), nil }

// Reveal returns the secret itself, for the one call that needs it.
func (s Secret) Reveal() string { return string(s) }
```

`Reveal` makes the one legitimate use easy to find in review. Two more leaks hide in error messages. `url.Parse` repeats its input: parsing `postgres://orders:hunter2@db:54x32/orders` returns `parse "postgres://orders:hunter2@db:54x32/orders": invalid port ":54x32" after host`, so `Load` reports a bad `DATABASE_URL` in its own words and never wraps that error (`url.URL` has a `Redacted` method for the case where you need to print one). And a struct logged whole logs every field added to it later, so `Config` gets a `LogValue` that lists, by name, what is safe to log at start-up:

```text
{"time":"2026-12-13T01:00:02.204571708-08:00","level":"INFO","msg":"starting","config":{"addr":":8081","admin_addr":":9090","log_level":"DEBUG","shutdown_timeout":"20s","tracing":false}}
```

### When the standard library is not enough

`Load` is 50 lines for six settings. Past twenty or so, or with files layered under the environment, teams reach for a library:

| Library | What it does | Testable without the real environment | Notes |
|---|---|---|---|
| `kelseyhightower/envconfig` | Fills a struct from `PREFIX_FIELD` variables; tags `default`, `required`, `split_words` | No: reads the process environment | The classic; last release v1.4.0 in 2019, about 7,800 importing modules |
| `sethvargo/go-envconfig` | Fills a struct from `env:"PORT, required"` tags, with `default=` and nested prefixes | Yes: a `Lookuper`, and `MapLookuper` for tests | Takes a `context`; actively released |
| `knadh/koanf/v2` | Merges providers (files, environment, flags, remote stores) and parsers (JSON, YAML, TOML) into one tree, in the order you choose | Yes: providers are values | Its README presents it as a lighter alternative to viper |
| `spf13/viper` | A "registry" for configuration from files, environment, flags and remote stores, with live reload | Only with `viper.New()` instances | Lowercases every key; the package-level instance is the documented default |

The argument against viper is in its own README. Its section "Viper or Vipers?" says that using the global instance "is generally discouraged as it makes testing harder and can lead to unexpected behavior", and that it may be deprecated; its FAQ answers "Does Viper support case sensitive keys?" with "No". The habit it encourages is the Python one: `viper.GetInt("workers")` anywhere in the code, at the moment of use, with no validation at start-up.

This course's position: write `Load` by hand until it hurts; then use `go-envconfig` (environment only) or koanf (files plus environment), and keep the shape: one call in `main`, a typed struct out, validation that names the setting, nothing reading configuration after start-up.

## Logging with `log/slog`

`log/slog` arrived in Go 1.21 to give the ecosystem one structured-logging front end. Jonathan Amsterdam's [Go blog post](https://go.dev/blog/slog) explains the split it is built on: a `Logger` is the API your code calls, and a `Handler` is the back end that decides whether a record is wanted and how it is written. Your code depends only on `*slog.Logger`; `main` decides JSON or text, the level, and any wrapping.

```go
// newLogger is called once, in main. The LevelVar lets an admin endpoint
// change the level of a running process.
func newLogger(w io.Writer, level *slog.LevelVar) *slog.Logger {
	h := slog.NewJSONHandler(w, &slog.HandlerOptions{Level: level})
	return slog.New(contextHandler{h})
}
```

`JSONHandler` writes one object per line for the log pipeline; `TextHandler` writes `key=value` for a terminal. `HandlerOptions.Level` takes a constant level or a `*slog.LevelVar`, which is safe to change from any goroutine: an endpoint on the admin listener can turn on debug logging in one running replica without a restart that would destroy the state you are debugging.

**Attributes, not formatted strings.** `log.InfoContext(ctx, "order placed", "amount_cents", cents)` keeps the message constant and the values typed. The alternating key-value form is convenient; `LogAttrs` with `slog.String`, `slog.Int` is faster and cannot get the pairs out of step (`go vet`'s `slog` check reports a key with no value in the alternating form).

**`With` makes a child logger** carrying attributes that every line from it will have. The handler pre-formats them once, which the measurements below show is real money:

```go
func (h *orderHandler) placeOrder(w http.ResponseWriter, r *http.Request) {
	ctx := r.Context()
	log := h.log.With("order_id", r.PathValue("id"))
	cents, err := strconv.Atoi(r.FormValue("cents"))
	if err != nil {
		http.Error(w, "cents must be a whole number", http.StatusBadRequest)
		return
	}
	log.DebugContext(ctx, "charging", "amount_cents", cents)
	if err := charge(ctx, cents); err != nil {
		// Logged once, here at the boundary, with everything known about it.
		log.ErrorContext(ctx, "place order failed", "err", err, "amount_cents", cents)
		http.Error(w, "payment failed", http.StatusPaymentRequired)
		return
	}
	log.InfoContext(ctx, "order placed", "amount_cents", cents)
}
```

**`LogValuer` defers work and controls what is shown.** A type with `LogValue() slog.Value` is asked for its value only when a record is handled, so an expensive summary costs nothing at a disabled level, and it chooses its own representation, which is how `Secret` and `Config` redact.

**Context carries request-scoped values into every line.** The `...Context` methods pass `ctx` to the handler, and the package recommends passing a context whenever one is available. The standard handlers ignore it; a small wrapper reads the request ID (or, below, the trace ID) and adds it:

```go
// contextHandler adds the request ID carried by ctx to every record logged
// with a context. Everything else is the wrapped handler's job.
type contextHandler struct{ slog.Handler }

func (h contextHandler) Handle(ctx context.Context, r slog.Record) error {
	if id, ok := ctx.Value(requestIDKey{}).(string); ok {
		r.AddAttrs(slog.String("request_id", id))
	}
	return h.Handler.Handle(ctx, r)
}

// WithAttrs and WithGroup must re-wrap: the embedded methods would return the
// inner handler, and every logger made with With would lose Handle above.
func (h contextHandler) WithAttrs(attrs []slog.Attr) slog.Handler {
	return contextHandler{h.Handler.WithAttrs(attrs)}
}

func (h contextHandler) WithGroup(name string) slog.Handler {
	return contextHandler{h.Handler.WithGroup(name)}
}
```

Embedding saves writing `Enabled`, but the last two methods are not optional: without them `logger.With(...)` calls the embedded `WithAttrs`, which returns the inner JSON handler, unwrapped. Two requests through the service, then the same wrapper without those methods:

```text
{"time":"2026-12-13T01:15:27.329348608-08:00","level":"INFO","msg":"order placed","order_id":"A-1001","amount_cents":4200,"request_id":"N3DQ4DBSAHPK"}
{"time":"2026-12-13T01:15:27.329428508-08:00","level":"DEBUG","msg":"charging","order_id":"A-1002","amount_cents":9900,"request_id":"WLEUEOUM5MFA"}
{"time":"2026-12-13T01:15:27.329433198-08:00","level":"ERROR","msg":"place order failed","order_id":"A-1002","err":"charge 9900 cents: card declined","amount_cents":9900,"request_id":"WLEUEOUM5MFA"}
--- a wrapper that only overrides Handle:
{"time":"2026-12-13T01:15:27.329440609-08:00","level":"INFO","msg":"direct","request_id":"req-1"}
{"time":"2026-12-13T01:15:27.329442959-08:00","level":"INFO","msg":"through With","order_id":"A-1003"}
```

The `DEBUG` line appears because `main` called `level.Set(slog.LevelDebug)` between the requests. The last line has silently lost its `request_id`, as would every line from a logger derived with `With`.

### Where the logger comes from, and what to log

The logger is a dependency like the database: built in `main`, passed to constructors, stored in the struct that uses it. A test hands in a logger writing to a buffer and asserts on the parsed lines.

`slog.Default()` is the honest exception. `slog.SetDefault` also redirects the old `log` package, so calling it once in `main` sends every `log.Printf` in your dependencies through your JSON handler, which is worth doing. Calling `slog.Info` from your own packages is the package-level state the configuration section rejected: a test cannot capture it without mutating the process. Inject the logger in code you write; set the default for code you do not.

What goes in a line, and at which level:

- **Errors are logged once, where they are handled.** `charge` returns its error with context; the handler at the boundary logs it and turns it into a response. Logging and also returning produces two lines for one failure; Google's best practices, "Logging errors", say that if you return an error it is usually better not to log it yourself. [Errors are values](/learn/go/errors-and-types/errors-are-values) develops handling an error once.
- **ERROR means a person should look**: a request failed in a way the service did not intend. A client's 4xx is not an ERROR.
- **INFO is the event stream you want in production**: one line per request (the access log middleware from [net/http done right](/learn/go/services-in-go/net-http-done-right)), plus start-up, shutdown and state changes.
- **DEBUG is off in production**, and is what the `LevelVar` turns on.

### What a log call costs

Each case run with `testing.Benchmark` on one core, writing to a writer that discards its input (`io.Discard` itself is special-cased by package `log`), median of five runs. The values are variables, as they would be in a handler:

| Call | Time | Allocations |
|---|---|---|
| `Debug` with 5 key-value attributes, level INFO (disabled) | 37 ns | 4 |
| `Debug(fmt.Sprintf(...))` with the same values, disabled | 184 ns | 6 |
| `Info`, JSON handler, 5 key-value attributes | 581 ns | 4 |
| `LogAttrs`, JSON handler, 5 typed attributes | 479 ns | 0 |
| `Info` from a `With` logger holding the 5 attributes | 267 ns | 0 |
| `Info`, text handler, 5 key-value attributes | 651 ns | 4 |
| `log.Printf`, same content | 260 ns | 5 |
| zap `Info`, JSON, 5 typed fields | 409 ns | 1 |
| zap `Debug`, disabled, 5 typed fields | 59 ns | 1 |

A disabled call is not free: the package documentation's "Performance considerations" says the arguments are always evaluated, and converting five values to `any` cost four allocations before `Debug` could check the level. In a hot loop, guard with `if log.Enabled(ctx, slog.LevelDebug)`, or use `LogAttrs`. A formatted message is the worst of both: 184 ns and six allocations to build a string that is thrown away. And at 0.6 µs a line, a service writing ten lines for each of 1,000 requests a second spends about 6 ms of CPU a second, 0.6% of a core, against the 5.6 µs a line that [Observability in code](/learn/senior-craft/software-craft/observability-in-code) measured for Python's `logging`. The cost that matters is the bytes you ship and store, not the CPU.

### zap, zerolog, and whether to migrate

Before 1.21, structured logging in Go meant zap (Uber) or zerolog. zap's README benchmarks show zerolog ahead of zap and slog behind both; measured here, zap's JSON line took 409 ns to slog's 479 to 581. The slog post says replacing them "was never a goal": the point was a common front end, and zap ships a slog handler (`go.uber.org/zap/exp/zapslog`), so a library can accept a `*slog.Logger` while the binary keeps zap underneath.

This course's position: new services use slog. An existing zap service does not migrate for its own sake; it changes signatures to `*slog.Logger` as it touches them and keeps zap's encoder. A difference of 100 ns a line matters only if logging shows up in a profile, which it rarely does.

## Metrics: four signals, bounded labels

Google's *Site Reliability Engineering* book names four golden signals: latency, traffic, errors and saturation. For an HTTP service the first three come from one histogram of request durations by route and status code (its count is traffic, the 5xx share is errors); saturation is goroutines, heap and database connections in use.

Prometheus's "Metric and label naming" page sets the conventions: base units (seconds, bytes), the unit as a plural suffix, `_total` on counters, and a single-word application prefix where a metric is your domain's. Its caution on labels is the one that matters: every combination of label values is a new time series, so never label with user IDs, email addresses or anything else unbounded. "Instrumentation" adds a budget: keep a metric's cardinality below 10 where you can, and look for alternatives above 100.

```go
// instrument wraps the whole mux. The mux sets r.Pattern while it routes,
// so the label is read after next.ServeHTTP returns, never before.
func (m *httpMetrics) instrument(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		sw := &statusWriter{ResponseWriter: w, code: http.StatusOK}
		next.ServeHTTP(sw, r)
		route := r.Pattern // "GET /orders/{id}"; Go 1.23+
		if route == "" {
			route = "unmatched" // 404s and redirects: never the raw path
		}
		m.duration.WithLabelValues(route, strconv.Itoa(sw.code)).Observe(time.Since(start).Seconds())
	})
}
```

`Request.Pattern` arrived in Go 1.23: "the ServeMux pattern (if any) that matched the request". The mechanism decides where the line goes. `ServeMux.ServeHTTP` finds the handler and assigns `r.Pattern` on the request it was given, then calls the handler. A middleware that wraps the mux sees the field only after `next.ServeHTTP` returns, and only if nothing between it and the mux replaced the request: a middleware that calls `r.WithContext` passes the mux a copy, and the mux sets the pattern on the copy. Put the metrics middleware directly around the mux, or every label reads `unmatched`. Requests that match no route (scanners, typos, a wrong method) have an empty pattern, and they are exactly the traffic an attacker controls, so they share one label.

The same traffic through this histogram and through the opening's counter labelled by raw path: a thousand `GET /orders/A-<n>` and a thousand `GET /wp-admin/<n>.php`.

```text
route pattern:    26 series,    2557 bytes per scrape
raw path:       2000 series,   69821 bytes per scrape
```

The 26 are two label sets (the route at 200, `unmatched` at 404) times 13 series: ten buckets, `+Inf`, `_sum` and `_count`. The raw path's 2,000 are counters; as histograms they would be 26,000. The incident version is a label added for a good reason: `user_id` on the latency histogram, to find which customers are slow. At 200,000 active users and 13 series per value that is 2.6 million series from one replica, held in the Prometheus server's memory. Per-user latency is a question for logs and traces, which are priced per event, not per series.

The histogram is registered on a `prometheus.NewRegistry()` that `main` owns, not on the global default that `promauto` and `prometheus.MustRegister` use, so a test can build two servers without a duplicate-registration panic and read back exactly what its server recorded.

**Runtime metrics.** `runtime/metrics` is the stable interface to the runtime's own measurements (heap, GC pauses, goroutines, scheduler latency), keyed by name and unit, with a set that evolves across releases; `collectors.NewGoCollector()` exports them in Prometheus form (with the process collector, it added 38 series to the registry above). `expvar` is the older standard-library option, JSON at `/debug/vars`; it registers that handler on `http.DefaultServeMux` in its `init`, just as pprof does, with your command line among the published variables.

## Tracing with OpenTelemetry

In Go, tracing is three pieces of wiring. A tracer provider, built in `main`, decides what is sampled and where spans go:

```go
// newTracerProvider samples a fraction of new traces, follows the caller's
// decision for traces that arrive with a traceparent, and batches spans to exp.
func newTracerProvider(exp sdktrace.SpanExporter, service string, ratio float64) *sdktrace.TracerProvider {
	return sdktrace.NewTracerProvider(
		sdktrace.WithBatcher(exp),
		sdktrace.WithSampler(sdktrace.ParentBased(sdktrace.TraceIDRatioBased(ratio))),
		sdktrace.WithResource(resource.NewSchemaless(semconv.ServiceName(service))),
	)
}
```

The exporter is `otlptracehttp.New(ctx)`, which sends OTLP to a collector and reads the standard `OTEL_EXPORTER_OTLP_ENDPOINT` variable itself. Then `otelhttp` instruments both directions: `otelhttp.NewHandler` around the server's mux starts a server span for each request, continuing the trace from an incoming `traceparent` header; `otelhttp.NewTransport` in the HTTP client starts a client span and writes `traceparent` into each outgoing request. Code in between only has to pass `r.Context()` along, which [context and cancellation](/learn/go/concurrency/context-and-cancellation) has made a habit:

```go
	client := &http.Client{Transport: otelhttp.NewTransport(http.DefaultTransport,
		otelhttp.WithTracerProvider(tp), otelhttp.WithPropagators(prop))}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /checkout/{id}", func(w http.ResponseWriter, r *http.Request) {
		ctx := r.Context()
		log.InfoContext(ctx, "checkout", "order_id", r.PathValue("id"))
		req, _ := http.NewRequestWithContext(ctx, "GET", backURL+"/orders/"+r.PathValue("id"), nil)
```

Logs join traces through the same handler-wrapping trick as the request ID: `trace.SpanContextFromContext(ctx)` gives the current span, and a `traceHandler` adds `trace_id` and `span_id` to every record. Two services in one process on loopback, one request through both, spans printed one per line:

```text
{"level":"INFO","msg":"checkout","service":"checkout","order_id":"A-1001","trace_id":"9c348f6ca4e7f56eb62a894da0eca07b","span_id":"00026231c9a52160"}
{"level":"INFO","msg":"load order","service":"orders","order_id":"A-1001","traceparent":"00-9c348f6ca4e7f56eb62a894da0eca07b-1be2dd3956d6f493-01","trace_id":"9c348f6ca4e7f56eb62a894da0eca07b","span_id":"1e35d5469b6b8a3d"}
span orders   GET /orders/{id}       server  trace=9c348f6ca4e7f56eb62a894da0eca07b span=1e35d5469b6b8a3d parent=1be2dd3956d6f493
span checkout GET                    client  trace=9c348f6ca4e7f56eb62a894da0eca07b span=1be2dd3956d6f493 parent=00026231c9a52160
span checkout GET /checkout/{id}     server  trace=9c348f6ca4e7f56eb62a894da0eca07b span=00026231c9a52160 parent=0000000000000000
```

Follow the IDs. The checkout server span (`0002…`) is the root. Its client span (`1be2…`) is the parent in the `traceparent` the orders service received, and so the parent of the orders server span. Both services' log lines carry trace `9c34…`, so one search returns both, and an error report that quotes the trace ID opens the whole picture. Server spans are named by route pattern through `otelhttp.WithSpanNameFormatter`, which `otelhttp` calls again after the mux has set `r.Pattern`; client spans are named by method only (`GET`), since the client cannot know the server's route.

**Sampling.** The SDK's default sampler is `parentbased_always_on`: every trace is recorded. `ParentBased(TraceIDRatioBased(0.1))` keeps a tenth of new traces and, for a request that arrives with a `traceparent`, follows the caller's decision, so a trace is never half-sampled across services. That is head sampling, decided before anything is known about the request; keeping every error and slow trace needs tail sampling, which happens in the OpenTelemetry collector, not in the Go process.

The OpenTelemetry Go getting-started guide registers the provider globally with `otel.SetTracerProvider`. That is global state, and the pragmatic exception: instrumentation inside third-party libraries has no other way to find a provider. Set it once in `main`, and pass the provider explicitly (`otelhttp.WithTracerProvider`) in your own code, as the demonstration does.

## pprof on its own listener

`net/http/pprof` serves the runtime's profiles over HTTP. Importing it for its side effect registers five handlers on `http.DefaultServeMux` in an `init` function, which is safe only if nothing serves the default mux; the opening's service serves it to the internet. Mount the handlers on a mux of your own, on a loopback-only listener:

```go
// pprofMux mounts the profiling handlers explicitly, on a mux of our own.
func pprofMux() *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /debug/pprof/", pprof.Index) // heap, goroutine, allocs, block, mutex, ...
	mux.HandleFunc("GET /debug/pprof/cmdline", pprof.Cmdline)
	mux.HandleFunc("GET /debug/pprof/profile", pprof.Profile) // CPU, ?seconds=30
	mux.HandleFunc("GET /debug/pprof/symbol", pprof.Symbol)
	mux.HandleFunc("GET /debug/pprof/trace", pprof.Trace) // execution trace
	return mux
}
```

A service then has three listeners: the public API; an internal port for metrics and health checks, which the kubelet and Prometheus can reach and the load balancer does not route; and pprof on `127.0.0.1`, reached with `kubectl port-forward`. Asked for the pprof index on each:

```text
127.0.0.1:47461/debug/pprof/             404
127.0.0.1:47462/debug/pprof/             404
127.0.0.1:47463/debug/pprof/             200
```

The index on Go 1.27 lists `allocs`, `block`, `cmdline`, `goroutine`, `goroutineleak`, `heap`, `mutex`, `profile`, `symbol`, `threadcreate` and `trace`; `block` and `mutex` stay empty until the program sets `runtime.SetBlockProfileRate` or `runtime.SetMutexProfileFraction`. Reading one is a command: `go tool pprof -top http://127.0.0.1:6060/debug/pprof/heap` lists the functions holding the most live memory, and `-http=:8000` opens the flame graph. `profile?seconds=30` samples the CPU for 30 seconds: not something a crawler should be able to start. Profiling in depth (reading flame graphs, comparing profiles, the execution tracer) belongs to the testing and tooling module's lesson on fuzzing, benchmarks and profiling.

## Health and readiness

The platform asks two questions, and the Kubernetes page "Liveness, Readiness, and Startup Probes" says what happens on each answer. A failed **liveness** probe restarts the container. A failed **readiness** probe removes the pod from the Service's endpoints and does not restart it. So each endpoint must check only what its consequence can fix:

```go
// live reports that the process can serve HTTP at all. It checks nothing
// else: a database outage must not make the platform restart every replica.
func (h *health) live(w http.ResponseWriter, r *http.Request) {
	w.Write([]byte("ok\n"))
}

// ready reports whether this replica should receive traffic now.
func (h *health) ready(w http.ResponseWriter, r *http.Request) {
	if h.draining.Load() {
		http.Error(w, "draining", http.StatusServiceUnavailable)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), time.Second)
	defer cancel()
	if err := h.db.PingContext(ctx); err != nil {
		http.Error(w, "database unavailable", http.StatusServiceUnavailable)
		return
	}
	w.Write([]byte("ok\n"))
}
```

A restart cannot fix a database outage, so a liveness probe that pings the database restarts every replica in a loop; the Kubernetes page warns that careless liveness probes cause cascading failures. Readiness checks the dependencies without which every request would fail, with a short timeout. The `draining` flag is set when shutdown starts: readiness fails, new requests stop arriving, and only then does `Shutdown` close the listener. [net/http done right](/learn/go/services-in-go/net-http-done-right) covers `Shutdown`; the next lesson puts the order in `run`. With the fake database down:

```text
127.0.0.1:47462/livez                    ok
 200
127.0.0.1:47462/readyz                   database unavailable
 503
```

## What the community settled on, and where it still argues

Settled: configuration from the environment, validated at start-up; structured logs with constant messages; `log/slog` as the API libraries accept; route templates, never IDs, as metric labels; OpenTelemetry and W3C trace context for tracing; pprof never on the public port; liveness that checks only the process. The disagreements:

- **Injected logger or `slog.Default`.** Many services call `slog.Info` everywhere, arguing that logging is ambient and threading a logger through constructors is noise. Google's best practices on global state, and anyone who has asserted on log output in parallel tests, argue the other way. This course injects into its own code and sets the default for third-party code.
- **Logger in the context.** Some teams put a request-scoped `*slog.Logger` in `context.Context`. The context lesson's rule (values for request-scoped data only, never for dependencies) argues against it; the handler that reads IDs from the context gives the same lines without hiding a dependency.
- **Prometheus client or OpenTelemetry metrics.** The Prometheus client is simpler and older; OpenTelemetry's metrics API gives one SDK and one OTLP export path for all three signals. Choose by where the data goes, and do not run both in one service.

## When to break the rule

- **A command-line tool** may use the package-level `flag.String` and `log.Fatal`: one `main`, no log pipeline.
- **A hot loop** skips the logger: count in a local variable and log a summary, or guard with `Enabled`.
- **A label with more than 100 values** is acceptable when the set is fixed, such as route patterns on a service with 150 routes; never when it grows with users or data.
- **pprof on the main listener** is acceptable for an internal service behind authentication, mounted explicitly, never by the blank import.

## How it fails in production

**The deploy succeeds and every request fails.** Symptom: health checks pass, every database call returns `context deadline exceeded`, starting at the deploy. Diagnosis: a timeout read with `strconv.Atoi` and an ignored error, now zero because a variable was renamed in the deployment manifest. Fix: `Load` with validation, so the rename stops the rollout with `DB_TIMEOUT_MS is required`.

**A password in the log platform.** Symptom: a secret scanner finds database credentials in logs retained for a year. Diagnosis: a configuration struct logged at start-up through the JSON handler; its `String` method redacted in the developer's terminal and nowhere else. Fix: a `Secret` type with all four printing methods, a `LogValue` on `Config`, a test that greps the JSON output (the first exercise); then rotate the credential.

**Prometheus runs out of memory after a release.** Symptom: scrapes slow down, the Prometheus server is OOM-killed, every dashboard it feeds goes blank. Diagnosis: `topk(10, count by (__name__)({__name__=~".+"}))` shows one histogram with hundreds of thousands of series; its `path` or `user_id` label has one value per entity. Fix: label by `r.Pattern`, collapse unmatched routes, drop the series with a relabelling rule until the release is rolled back.

**Every replica restarts during a database failover.** Symptom: a 30-second database failover becomes a five-minute outage, with containers restarting in waves. Diagnosis: the liveness probe pings the database; the kubelet restarted every pod, and the restarts stampeded the new primary with connection attempts. Fix: liveness checks only the process; the database belongs in readiness.

## What a reviewer flags

- **`os.Getenv` outside `main` or `Load`.** Fix: a field on `Config`, passed in.
- **`strconv.Atoi(os.Getenv(...))` with the error dropped.** Fix: parse, range-check, and report with the variable's name.
- **A credential typed `string`, or a secret type with only `String`.** Fix: `Secret` with `String`, `GoString`, `LogValue` and `MarshalJSON`; never wrap `url.Parse` errors of a URL that holds one.
- **`fmt.Sprintf` inside a log call.** Fix: a constant message and attributes.
- **A `slog.Handler` wrapper without `WithAttrs` and `WithGroup`.** Fix: re-wrap in both.
- **The same error logged at every layer.** Fix: return it with context; log once where it is handled.
- **A metric label from `r.URL.Path`, a user, or any ID.** Fix: `r.Pattern` read after the mux, `unmatched` for the rest.
- **`promauto` or `prometheus.MustRegister` in library code.** Fix: a registry created in `main` and passed in.
- **`import _ "net/http/pprof"` with a server on the default mux.** Fix: mount the handlers on a loopback-only mux.
- **A liveness endpoint that checks dependencies.** Fix: move them to readiness.

## Exercises

Both use only the standard library: the environment arrives as a function, and metrics go through a small interface that is a Prometheus histogram in production.

```exercise
id: load-the-config-once
title: "Fix it: a configuration that fails late and prints its password"
prompt: |
  `Load` reads the orders service's configuration, and it is the habit the
  lesson opens with: a malformed `WORKERS` or `REQUEST_TIMEOUT` is silently
  replaced by zero, a missing `DATABASE_URL` is not noticed until the first
  query, and the configuration, logged at start-up, prints the database
  password.

  Make `Load` the place where a bad deploy stops:

  - `DATABASE_URL` is required, and must parse as a URL with the `postgres`
    scheme. If it does not, the error must not contain the URL: it holds a
    password.
  - `WORKERS` must be a whole number of at least 1 and `REQUEST_TIMEOUT` a
    positive duration (`2s`). An error names the variable and the bad value.
  - Every problem is reported in one error, not just the first.
  - The password never appears however a `Config` is printed: `fmt` with
    `%v`, `%+v` or `%#v`, or slog's text and JSON handlers.

  The defaults (`:8080`, 4 workers, 5s) stay. Done when the tests pass.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"strconv"
    	"time"
    )

    // Secret holds a credential.
    type Secret string

    // Config is the orders service's configuration.
    type Config struct {
    	Addr        string
    	DatabaseURL Secret
    	Workers     int
    	Timeout     time.Duration
    }

    // Load reads the configuration through getenv: os.Getenv in main, a map in
    // tests. ADDR, WORKERS and REQUEST_TIMEOUT have defaults; DATABASE_URL does not.
    func Load(getenv func(string) string) (Config, error) {
    	cfg := Config{Addr: ":8080", Workers: 4, Timeout: 5 * time.Second}
    	if v := getenv("ADDR"); v != "" {
    		cfg.Addr = v
    	}
    	cfg.DatabaseURL = Secret(getenv("DATABASE_URL"))
    	if v := getenv("WORKERS"); v != "" {
    		cfg.Workers, _ = strconv.Atoi(v)
    	}
    	if v := getenv("REQUEST_TIMEOUT"); v != "" {
    		cfg.Timeout, _ = time.ParseDuration(v)
    	}
    	return cfg, nil
    }
test_file:
  go: |
    package exercise_test

    import (
    	"bytes"
    	"fmt"
    	"log/slog"
    	"strings"
    	"testing"
    	"time"

    	"exercise"
    )

    const dsn = "postgres://orders:hunter2@db:5432/orders"

    // env returns a getenv that reads from m, as os.Getenv reads the process's
    // environment.
    func env(m map[string]string) func(string) string {
    	return func(key string) string { return m[key] }
    }

    // mustMention fails the test unless err's message contains every word.
    func mustMention(t *testing.T, err error, words ...string) {
    	t.Helper()
    	if err == nil {
    		t.Fatalf("Load returned no error; want one mentioning %q", words)
    	}
    	for _, w := range words {
    		if !strings.Contains(err.Error(), w) {
    			t.Errorf("Load error = %q; want it to mention %q", err, w)
    		}
    	}
    }

    func TestLoadsEveryVariable(t *testing.T) {
    	cfg, err := exercise.Load(env(map[string]string{
    		"ADDR": ":9000", "DATABASE_URL": dsn, "WORKERS": "8", "REQUEST_TIMEOUT": "2s",
    	}))
    	if err != nil {
    		t.Fatalf("Load: %v", err)
    	}
    	if cfg.Addr != ":9000" || string(cfg.DatabaseURL) != dsn || cfg.Workers != 8 || cfg.Timeout != 2*time.Second {
    		t.Errorf("Load = {%q %q %d %v}; want {\":9000\" %q 8 2s}", cfg.Addr, string(cfg.DatabaseURL), cfg.Workers, cfg.Timeout, dsn)
    	}
    }

    func TestAppliesDefaults(t *testing.T) {
    	cfg, err := exercise.Load(env(map[string]string{"DATABASE_URL": dsn}))
    	if err != nil {
    		t.Fatalf("Load: %v", err)
    	}
    	if cfg.Addr != ":8080" || cfg.Workers != 4 || cfg.Timeout != 5*time.Second {
    		t.Errorf("defaults = {%q %d %v}; want {\":8080\" 4 5s}", cfg.Addr, cfg.Workers, cfg.Timeout)
    	}
    }

    func TestRequiresDatabaseURL(t *testing.T) {
    	_, err := exercise.Load(env(map[string]string{"WORKERS": "8"}))
    	mustMention(t, err, "DATABASE_URL")
    }

    func TestRejectsMalformedValuesNamingVariableAndValue(t *testing.T) {
    	_, err := exercise.Load(env(map[string]string{"DATABASE_URL": dsn, "WORKERS": "eight"}))
    	mustMention(t, err, "WORKERS", "eight")

    	_, err = exercise.Load(env(map[string]string{"DATABASE_URL": dsn, "REQUEST_TIMEOUT": "5"}))
    	mustMention(t, err, "REQUEST_TIMEOUT", "5")
    }

    func TestRejectsValuesOutOfRange(t *testing.T) {
    	_, err := exercise.Load(env(map[string]string{"DATABASE_URL": dsn, "WORKERS": "0"}))
    	mustMention(t, err, "WORKERS")

    	_, err = exercise.Load(env(map[string]string{"DATABASE_URL": dsn, "REQUEST_TIMEOUT": "-1s"}))
    	mustMention(t, err, "REQUEST_TIMEOUT")
    }

    func TestReportsEveryProblemAtOnce(t *testing.T) {
    	_, err := exercise.Load(env(map[string]string{"WORKERS": "lots", "REQUEST_TIMEOUT": "soon"}))
    	mustMention(t, err, "DATABASE_URL", "WORKERS", "REQUEST_TIMEOUT")
    }

    func TestAnUnparseableDatabaseURLIsReportedWithoutThePassword(t *testing.T) {
    	_, err := exercise.Load(env(map[string]string{"DATABASE_URL": "postgres://orders:hunter2@db:54x2/orders"}))
    	mustMention(t, err, "DATABASE_URL")
    	if err != nil && strings.Contains(err.Error(), "hunter2") {
    		t.Errorf("Load error = %q; it contains the password", err)
    	}
    }

    func TestNeverPrintsThePassword(t *testing.T) {
    	cfg, err := exercise.Load(env(map[string]string{"DATABASE_URL": dsn}))
    	if err != nil {
    		t.Fatalf("Load: %v", err)
    	}
    	var text, json bytes.Buffer
    	slog.New(slog.NewTextHandler(&text, nil)).Info("starting", "config", cfg)
    	slog.New(slog.NewJSONHandler(&json, nil)).Info("starting", "config", cfg)
    	for name, out := range map[string]string{
    		"fmt %v":            fmt.Sprintf("%v", cfg),
    		"fmt %+v":           fmt.Sprintf("%+v", cfg),
    		"fmt %#v":           fmt.Sprintf("%#v", cfg),
    		"fmt of the URL":    fmt.Sprint(cfg.DatabaseURL),
    		"slog text handler": text.String(),
    		"slog JSON handler": json.String(),
    	} {
    		if strings.Contains(out, "hunter2") {
    			t.Errorf("%s printed the password: %s", name, out)
    		}
    	}
    }
hints:
  - "`errors.Join` returns nil when given no errors, so collect problems in a slice and join them once at the end."
  - "Each printer calls a different method: `fmt` uses `String` for `%v` and `GoString` for `%#v`; slog uses `LogValue`; slog's JSON handler hands nested structs to `encoding/json`, which uses `MarshalJSON`."
  - "Run the starter's tests first: the failing messages show which printer leaked."
```

```exercise
id: label-by-route-pattern
title: "Make it idiomatic: take the route label from the router"
prompt: |
  `Instrument` records every request's route, status code and duration, and
  every test passes. To keep one metric series per route rather than one per
  order, it maps the URL back to a route with a hand-written table of
  regular expressions, which duplicates the mux's routing and drifts from it
  the first time someone adds a route and forgets the table: the new
  route's traffic is labelled `unmatched`, or worse, someone "fixes" that by
  falling back to the raw path.

  Since Go 1.23 the mux tells you which pattern it matched. Take the route
  label from the router: delete the table, and label each request with the
  pattern the `ServeMux` matched, using `unmatched` for requests that
  matched no route (404s, 405s). The middleware must not look at the URL at
  all: no `regexp`, no `r.URL`, no `RequestURI`.

  Done when the tests still pass and the checks are quiet.
languages: [go]
starter:
  go: |
    package exercise

    import (
    	"io"
    	"net/http"
    	"regexp"
    	"time"
    )

    // Recorder receives one observation per request. In production it is a
    // Prometheus histogram with route and code labels.
    type Recorder interface {
    	Observe(route string, code int, d time.Duration)
    }

    // NewMux returns the orders API's routes.
    func NewMux() *http.ServeMux {
    	mux := http.NewServeMux()
    	mux.HandleFunc("POST /orders", func(w http.ResponseWriter, r *http.Request) {
    		w.WriteHeader(http.StatusCreated)
    	})
    	mux.HandleFunc("GET /orders/{id}", func(w http.ResponseWriter, r *http.Request) {
    		if r.PathValue("id") == "missing" {
    			http.NotFound(w, r)
    			return
    		}
    		io.WriteString(w, r.PathValue("id"))
    	})
    	mux.HandleFunc("GET /orders/{id}/items/{item}", func(w http.ResponseWriter, r *http.Request) {
    		io.WriteString(w, r.PathValue("item"))
    	})
    	return mux
    }

    var (
    	orderPath     = regexp.MustCompile(`^/orders/[^/]+$`)
    	orderItemPath = regexp.MustCompile(`^/orders/[^/]+/items/[^/]+$`)
    )

    // routeOf maps a request to the route it is for, so that metrics get one
    // series per route rather than one per order.
    func routeOf(method, path string) string {
    	switch {
    	case method == "POST" && path == "/orders":
    		return "POST /orders"
    	case method == "GET" && orderPath.MatchString(path):
    		return "GET /orders/{id}"
    	case method == "GET" && orderItemPath.MatchString(path):
    		return "GET /orders/{id}/items/{item}"
    	}
    	return "unmatched"
    }

    // Instrument records the route, status code and duration of every request
    // that next serves.
    func Instrument(rec Recorder, next http.Handler) http.Handler {
    	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
    		start := time.Now()
    		sw := &statusWriter{ResponseWriter: w, code: http.StatusOK}
    		next.ServeHTTP(sw, r)
    		rec.Observe(routeOf(r.Method, r.URL.Path), sw.code, time.Since(start))
    	})
    }

    // statusWriter remembers the status code the handler wrote.
    type statusWriter struct {
    	http.ResponseWriter
    	code int
    }

    func (w *statusWriter) WriteHeader(code int) {
    	w.code = code
    	w.ResponseWriter.WriteHeader(code)
    }
test_file:
  go: |
    package exercise_test

    import (
    	"fmt"
    	"net/http/httptest"
    	"testing"
    	"time"

    	"exercise"
    )

    type observation struct {
    	route string
    	code  int
    }

    // recorder keeps every observation, as a histogram keeps one series per
    // distinct label set.
    type recorder struct{ seen []observation }

    func (r *recorder) Observe(route string, code int, d time.Duration) {
    	r.seen = append(r.seen, observation{route, code})
    }

    // serve sends one request through the instrumented API.
    func serve(t *testing.T, rec *recorder, method, path string) {
    	t.Helper()
    	exercise.Instrument(rec, exercise.NewMux()).ServeHTTP(httptest.NewRecorder(), httptest.NewRequest(method, path, nil))
    }

    func only(t *testing.T, rec *recorder, want observation) {
    	t.Helper()
    	if len(rec.seen) != 1 || rec.seen[0] != want {
    		t.Errorf("observations = %v; want exactly [%v]", rec.seen, want)
    	}
    }

    func TestLabelsARequestWithItsRoutePattern(t *testing.T) {
    	rec := &recorder{}
    	serve(t, rec, "GET", "/orders/A-1001")
    	only(t, rec, observation{"GET /orders/{id}", 200})
    }

    func TestLabelsNestedAndCreateRoutes(t *testing.T) {
    	rec := &recorder{}
    	serve(t, rec, "GET", "/orders/A-1001/items/3")
    	only(t, rec, observation{"GET /orders/{id}/items/{item}", 200})

    	rec = &recorder{}
    	serve(t, rec, "POST", "/orders")
    	only(t, rec, observation{"POST /orders", 201})
    }

    func TestRecordsTheStatusTheHandlerWrote(t *testing.T) {
    	rec := &recorder{}
    	serve(t, rec, "GET", "/orders/missing")
    	only(t, rec, observation{"GET /orders/{id}", 404})
    }

    func TestAThousandOrdersShareOneLabel(t *testing.T) {
    	rec := &recorder{}
    	for i := range 1000 {
    		serve(t, rec, "GET", fmt.Sprintf("/orders/A-%d", i))
    	}
    	routes := map[string]bool{}
    	for _, o := range rec.seen {
    		routes[o.route] = true
    	}
    	if len(routes) != 1 || !routes["GET /orders/{id}"] {
    		t.Errorf("1,000 orders produced route labels %v; want only \"GET /orders/{id}\"", routes)
    	}
    }

    func TestRequestsNoRouteMatchedShareOneLabel(t *testing.T) {
    	rec := &recorder{}
    	for i := range 1000 {
    		serve(t, rec, "GET", fmt.Sprintf("/wp-admin/%d.php", i))
    	}
    	serve(t, rec, "DELETE", "/orders/A-1001")
    	routes := map[string]int{}
    	for _, o := range rec.seen {
    		routes[o.route]++
    	}
    	if len(routes) != 1 || routes["unmatched"] != 1001 {
    		t.Errorf("1,001 unrouted requests produced route labels %v; want only \"unmatched\"", routes)
    	}
    }
forbid:
  - pattern: '"regexp"'
    message: "Route labels come from the router, not from matching the URL again: delete the table of regular expressions."
  - pattern: '\.URL\b'
    message: "The middleware should not read the URL at all: the route the mux matched is on the request after the mux has run."
  - pattern: '\bRequestURI\b'
    message: "The middleware should not read the URL at all: the route the mux matched is on the request after the mux has run."
hints:
  - "`http.Request` has a `Pattern` field. When does the mux fill it in, relative to the call to `next.ServeHTTP`?"
  - "The mux sets the field on the `*http.Request` it was given, which here is the same one `Instrument` holds."
```

## Senior signals

- You parse configuration once, in `main`, into a typed struct, and a bad deploy stops at start-up with a message naming every bad variable.
- You treat a secret as a type that redacts on every printing path, and you know that slog's JSON handler uses `encoding/json`, not `String`.
- You build the logger in `main`, inject it, set `slog.SetDefault` only for third-party code, and log an error once, where it is handled.
- You can price a log line (about half a microsecond, four allocations for a disabled call with key-value arguments) and know when the price matters.
- You label metrics by route pattern, read `r.Pattern` after the mux has run, collapse unmatched requests, and estimate a metric's series before you add a label.
- You join logs to traces with a trace ID taken from the context, and choose head sampling in the process and tail sampling in the collector.
- You serve pprof on loopback, metrics and probes on an internal port, and keep dependency checks out of liveness.

## Check yourself

```quiz
- q: |-
    What does this program print for the client?

    ```go
    type Token string

    func (Token) String() string { return "[REDACTED]" }

    type Client struct {
    	Name  string
    	Token Token
    }

    func main() {
    	c := Client{Name: "billing", Token: "tok_live_51H"}
    	slog.New(slog.NewJSONHandler(os.Stdout, nil)).Info("client", "c", c)
    }
    ```
  options: ["Nothing: it fails to compile, as Token is not a LogValuer", "`\"Token\":\"[REDACTED]\"`, because slog calls String on fields", "`\"Token\":\"tok_live_51H\"`, because encoding/json never calls String", "`\"c\":\"{billing [REDACTED]}\"`, because slog formats structs with fmt"]
  answer: 2
  explanation: >-
    The JSON handler gives a struct value to encoding/json, which looks for MarshalJSON and never calls String, so the token is printed. The text handler formats structs with fmt and would have redacted it, which is why this leak survives local testing. A secret type needs String, GoString, LogValue and MarshalJSON; LogValuer is optional, so it compiles.
- q: |-
    `metrics` wraps a request-ID middleware, which wraps the mux. What does it print?

    ```go
    mux := http.NewServeMux()
    mux.HandleFunc("GET /orders/{id}", func(w http.ResponseWriter, r *http.Request) {})

    withID := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
    	mux.ServeHTTP(w, r.WithContext(context.WithValue(r.Context(), ctxKey{}, "req-1")))
    })
    metrics := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
    	withID.ServeHTTP(w, r)
    	fmt.Printf("route=%q\n", r.Pattern)
    })

    metrics.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest("GET", "/orders/A-1", nil))
    ```
  options: ["`route=\"GET /orders/{id}\"`", "`route=\"\"`", "`route=\"/orders/A-1\"`", "It panics, as Pattern is read after routing"]
  answer: 1
  explanation: >-
    The mux sets Pattern on the request it receives, and the middleware in between passed it a copy made by WithContext, so the request metrics holds is never touched. Every label would read unmatched. Put the metrics middleware directly around the mux, or instrument each route where it is registered. Pattern is never the raw path, and reading an empty field does not panic.
- q: |-
    Which attributes does the line for `b` carry, besides time, level and msg?

    ```go
    type regionHandler struct{ slog.Handler }

    func (h regionHandler) Handle(ctx context.Context, r slog.Record) error {
    	r.AddAttrs(slog.String("region", "eu-west-1"))
    	return h.Handler.Handle(ctx, r)
    }

    func main() {
    	log := slog.New(regionHandler{slog.NewTextHandler(os.Stdout, nil)})
    	log.Info("a")
    	log.With("order_id", 7).Info("b")
    }
    ```
  options: ["None: With drops the wrapping handler's state", "`region=eu-west-1` only", "`order_id=7` and `region=eu-west-1`", "`order_id=7` only"]
  answer: 3
  explanation: >-
    With calls the handler's WithAttrs, and regionHandler inherits it from the embedded TextHandler, which returns a TextHandler that is no longer wrapped. The line for a has region; the line for b has only order_id. A wrapping handler must override WithAttrs and WithGroup to re-wrap what they return.
- q: >-
    A service logs at INFO. A hot loop calls log.Debug("item", "id", id, "price", price) on every iteration, with id a string and price an int. What does an allocation profile show for that line?
  options: ["Nothing, since a disabled call returns before using its arguments", "The JSON encoding of each record, which the handler then discards", "A single allocation per call, for copying the message string", "Allocations boxing the arguments into `any`, made before the level check"]
  answer: 3
  explanation: >-
    Arguments are evaluated before the call, and passing them as ...any converts each to an interface, which allocates for most values; measured, five such attributes cost four allocations and 37 ns with the level off. The handler never encodes a disabled record, and the constant message is not copied. Guard with log.Enabled or use LogAttrs in a loop that hot.
- q: >-
    A service's /livez handler pings the database with a one-second timeout and returns 503 when the ping fails. The database fails over, which takes 30 seconds. What happens, and what should change?
  options: ["Replicas leave the load balancer; this is the intended effect", "Every replica is restarted; the ping belongs in readiness", "Nothing, as the kubelet treats a 503 from a probe as healthy", "Replicas restart once; a longer ping timeout fixes it"]
  answer: 1
  explanation: >-
    A failed liveness probe restarts the container, and a restart cannot fix the database, so every replica restarts, and the restarts storm the new primary with connections. Readiness is the probe whose failure removes a pod from the endpoints without restarting it, so the database check belongs there. A longer timeout only delays the same restarts.
- q: |-
    `Load` calls this while reading the configuration. What does a reviewer flag?

    ```go
    func databaseURL(getenv func(string) string) (*url.URL, error) {
    	u, err := url.Parse(getenv("DATABASE_URL"))
    	if err != nil {
    		return nil, fmt.Errorf("DATABASE_URL: %w", err)
    	}
    	return u, nil
    }
    ```
  options: ["It should call `log.Fatal` here rather than return an error", "It should return a `url.URL` value rather than a pointer", "The wrapped error repeats the URL, password included", "It should use `%v`, so that callers cannot unwrap the error"]
  answer: 2
  explanation: >-
    url.Parse's error message quotes its input, so a malformed DATABASE_URL puts the password into the start-up error and from there into the logs; measured, the message was parse "postgres://orders:hunter2@db:5432x/orders": invalid port. Report the variable's name in your own words instead. Returning the error to main is right, and %w or a pointer changes nothing about the leak.
```
