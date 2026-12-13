// Command tracing runs two services in one process, a checkout front end and
// an orders back end, each instrumented with otelhttp, and makes one request
// through both. Spans are printed one per line (or sent over OTLP with -otlp),
// and both services' log lines carry the trace ID.
//
//	go run tracing.go -front 127.0.0.1:47451 -back 127.0.0.1:47452
package main

import (
	"context"
	"flag"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"os"
	"strings"

	"go.opentelemetry.io/contrib/instrumentation/net/http/otelhttp"
	"go.opentelemetry.io/otel/exporters/otlp/otlptrace/otlptracehttp"
	"go.opentelemetry.io/otel/propagation"
	"go.opentelemetry.io/otel/sdk/resource"
	sdktrace "go.opentelemetry.io/otel/sdk/trace"
	semconv "go.opentelemetry.io/otel/semconv/v1.45.0"
	"go.opentelemetry.io/otel/trace"
)

// newTracerProvider samples a fraction of new traces, follows the caller's
// decision for traces that arrive with a traceparent, and batches spans to exp.
func newTracerProvider(exp sdktrace.SpanExporter, service string, ratio float64) *sdktrace.TracerProvider {
	return sdktrace.NewTracerProvider(
		sdktrace.WithBatcher(exp),
		sdktrace.WithSampler(sdktrace.ParentBased(sdktrace.TraceIDRatioBased(ratio))),
		sdktrace.WithResource(resource.NewSchemaless(semconv.ServiceName(service))),
	)
}

// traceHandler copies the current span's IDs from the context onto every
// record, which is what joins a log line to its trace.
type traceHandler struct{ slog.Handler }

func (h traceHandler) Handle(ctx context.Context, r slog.Record) error {
	if sc := trace.SpanContextFromContext(ctx); sc.IsValid() {
		r.AddAttrs(slog.String("trace_id", sc.TraceID().String()), slog.String("span_id", sc.SpanID().String()))
	}
	return h.Handler.Handle(ctx, r)
}

func (h traceHandler) WithAttrs(as []slog.Attr) slog.Handler {
	return traceHandler{h.Handler.WithAttrs(as)}
}
func (h traceHandler) WithGroup(name string) slog.Handler {
	return traceHandler{h.Handler.WithGroup(name)}
}

// spanName names server spans by the route pattern once the mux has matched.
func spanName(operation string, r *http.Request) string {
	if r.Pattern != "" {
		return r.Pattern
	}
	return operation
}

func frontEnd(log *slog.Logger, tp trace.TracerProvider, prop propagation.TextMapPropagator, backURL string) http.Handler {
	client := &http.Client{Transport: otelhttp.NewTransport(http.DefaultTransport,
		otelhttp.WithTracerProvider(tp), otelhttp.WithPropagators(prop))}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /checkout/{id}", func(w http.ResponseWriter, r *http.Request) {
		ctx := r.Context()
		log.InfoContext(ctx, "checkout", "order_id", r.PathValue("id"))
		req, _ := http.NewRequestWithContext(ctx, "GET", backURL+"/orders/"+r.PathValue("id"), nil)
		resp, err := client.Do(req)
		if err != nil {
			log.ErrorContext(ctx, "checkout failed", "err", err)
			http.Error(w, "unavailable", http.StatusBadGateway)
			return
		}
		defer resp.Body.Close()
		io.Copy(w, resp.Body)
	})
	return otelhttp.NewHandler(mux, "checkout", otelhttp.WithTracerProvider(tp),
		otelhttp.WithPropagators(prop), otelhttp.WithSpanNameFormatter(spanName))
}

func backEnd(log *slog.Logger, tp trace.TracerProvider, prop propagation.TextMapPropagator) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /orders/{id}", func(w http.ResponseWriter, r *http.Request) {
		log.InfoContext(r.Context(), "load order", "order_id", r.PathValue("id"),
			"traceparent", r.Header.Get("Traceparent"))
		fmt.Fprintf(w, "order %s\n", r.PathValue("id"))
	})
	return otelhttp.NewHandler(mux, "orders", otelhttp.WithTracerProvider(tp),
		otelhttp.WithPropagators(prop), otelhttp.WithSpanNameFormatter(spanName))
}

// lineExporter prints each finished span on one line, for the demonstration.
type lineExporter struct{ w io.Writer }

func (e lineExporter) ExportSpans(_ context.Context, spans []sdktrace.ReadOnlySpan) error {
	for _, s := range spans {
		svc, _ := s.Resource().Set().Value(semconv.ServiceNameKey)
		fmt.Fprintf(e.w, "span %-8s %-22s %-7s trace=%s span=%s parent=%s\n", svc.AsString(), s.Name(),
			strings.ToLower(s.SpanKind().String()), s.SpanContext().TraceID(), s.SpanContext().SpanID(), s.Parent().SpanID())
	}
	return nil
}

func (lineExporter) Shutdown(context.Context) error { return nil }

func main() {
	front := flag.String("front", "127.0.0.1:47451", "front end listen address")
	back := flag.String("back", "127.0.0.1:47452", "back end listen address")
	otlp := flag.String("otlp", "", "OTLP/HTTP endpoint URL; empty prints spans")
	flag.Parse()
	ctx := context.Background()

	var exp sdktrace.SpanExporter = lineExporter{os.Stdout}
	if *otlp != "" {
		e, err := otlptracehttp.New(ctx, otlptracehttp.WithEndpointURL(*otlp))
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		exp = e
	}
	prop := propagation.TraceContext{}
	frontTP := newTracerProvider(exp, "checkout", 1)
	backTP := newTracerProvider(exp, "orders", 1)
	logger := slog.New(traceHandler{slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{
		ReplaceAttr: func(_ []string, a slog.Attr) slog.Attr {
			if a.Key == slog.TimeKey {
				return slog.Attr{} // keep the demonstration's output short
			}
			return a
		},
	})})

	for _, s := range []struct {
		addr string
		h    http.Handler
	}{
		{*front, frontEnd(logger.With("service", "checkout"), frontTP, prop, "http://"+*back)},
		{*back, backEnd(logger.With("service", "orders"), backTP, prop)},
	} {
		ln, err := net.Listen("tcp", s.addr)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		go http.Serve(ln, s.h)
	}

	resp, err := http.Get("http://" + *front + "/checkout/A-1001")
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	io.Copy(io.Discard, resp.Body)
	resp.Body.Close()

	// Shutdown flushes the batches; a service does this on its way out.
	backTP.Shutdown(ctx)
	frontTP.Shutdown(ctx)
}
