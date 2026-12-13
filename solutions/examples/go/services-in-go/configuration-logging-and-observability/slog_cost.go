// aux: measures the time and allocations of disabled and enabled log calls with slog, log and zap; the lesson's cost table
// Command slog_cost runs each case with testing.Benchmark, writing to a
// writer that drops its input (not io.Discard, which package log skips), and prints ns/op and allocs/op. Run it a few times; the lesson
// quotes the median of three runs.
package main

import (
	"context"
	"fmt"
	"io"
	"log"
	"log/slog"
	"testing"
	"time"

	"go.uber.org/zap"
	"go.uber.org/zap/zapcore"
)

// The values come from a request in real code; variables (not constants)
// keep the compiler from boxing them once at build time.
var (
	orderID = "A-1001"
	userID  = "u-42"
	cents   = 4200
	items   = 3
	took    = 1500 * time.Microsecond
)

// sink drops what is written to it, after the logger has done all its work.
type sink struct{}

func (sink) Write(p []byte) (int, error) { return len(p), nil }

func main() {
	var out io.Writer = sink{}
	jsonLog := slog.New(slog.NewJSONHandler(out, nil)) // INFO: Debug is disabled
	textLog := slog.New(slog.NewTextHandler(out, nil))
	withLog := jsonLog.With("order_id", orderID, "user_id", userID, "amount_cents", cents, "items", items, "took", took)
	stdLog := log.New(out, "", log.LstdFlags)
	enc := zapcore.NewJSONEncoder(zap.NewProductionEncoderConfig())
	zapLog := zap.New(zapcore.NewCore(enc, zapcore.AddSync(out), zapcore.InfoLevel))

	cases := []struct {
		name string
		fn   func()
	}{
		{"slog Debug, disabled, 5 attributes", func() {
			jsonLog.Debug("charging", "order_id", orderID, "user_id", userID, "amount_cents", cents, "items", items, "took", took)
		}},
		{"slog Debug, disabled, fmt.Sprintf message", func() {
			jsonLog.Debug(fmt.Sprintf("charging order %s for user %s: %d cents, %d items, %v", orderID, userID, cents, items, took))
		}},
		{"slog Info, JSON, 5 attributes", func() {
			jsonLog.Info("charging", "order_id", orderID, "user_id", userID, "amount_cents", cents, "items", items, "took", took)
		}},
		{"slog LogAttrs, JSON, 5 attributes", func() {
			jsonLog.LogAttrs(context.Background(), slog.LevelInfo, "charging", slog.String("order_id", orderID), slog.String("user_id", userID),
				slog.Int("amount_cents", cents), slog.Int("items", items), slog.Duration("took", took))
		}},
		{"slog Info, JSON, 5 attributes from With", func() {
			withLog.Info("charging")
		}},
		{"slog Info, text, 5 attributes", func() {
			textLog.Info("charging", "order_id", orderID, "user_id", userID, "amount_cents", cents, "items", items, "took", took)
		}},
		{"log.Printf, same content", func() {
			stdLog.Printf("charging order %s for user %s: %d cents, %d items, %v", orderID, userID, cents, items, took)
		}},
		{"zap Info, JSON, 5 fields", func() {
			zapLog.Info("charging", zap.String("order_id", orderID), zap.String("user_id", userID),
				zap.Int("amount_cents", cents), zap.Int("items", items), zap.Duration("took", took))
		}},
		{"zap Debug, disabled, 5 fields", func() {
			zapLog.Debug("charging", zap.String("order_id", orderID), zap.String("user_id", userID),
				zap.Int("amount_cents", cents), zap.Int("items", items), zap.Duration("took", took))
		}},
	}
	for _, c := range cases {
		r := testing.Benchmark(func(b *testing.B) {
			b.ReportAllocs()
			for b.Loop() {
				c.fn()
			}
		})
		fmt.Printf("%-45s %8.1f ns/op %3d allocs/op %5d B/op\n", c.name, float64(r.T.Nanoseconds())/float64(r.N), r.AllocsPerOp(), r.AllocedBytesPerOp())
	}
}
