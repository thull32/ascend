// Package render is the lesson's worked example before the fix: Render
// concatenates strings in a loop. The benchmark and its profiles are in the
// lesson; in a real module the test and benchmark live in render_test.go.
package render

import (
	"fmt"
	"strconv"
	"testing"
	"time"
)

// Sample is one measurement: a metric name, its labels already formatted
// (`method="GET",code="200"`), and a value.
type Sample struct {
	Name   string
	Labels string
	Value  float64
}

// Render returns samples as `name{labels} value` lines.
func Render(samples []Sample) string {
	out := ""
	for _, s := range samples {
		out += s.Name + "{" + s.Labels + "} " + strconv.FormatFloat(s.Value, 'g', -1, 64) + "\n"
	}
	return out
}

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

func TestRender(t *testing.T) {
	got := Render([]Sample{{Name: "up", Labels: `job="api"`, Value: 1}, {Name: "rps", Value: 2.5}})
	want := "up{job=\"api\"} 1\nrps{} 2.5\n"
	if got != want {
		t.Errorf("Render = %q, want %q", got, want)
	}
}

// TestRenderSpeed is timeit, transliterated: the habit the lesson opens with.
func TestRenderSpeed(t *testing.T) {
	s := samples(1000)
	start := time.Now()
	for range 100 {
		Render(s)
	}
	t.Logf("Render: %v per call", time.Since(start)/100)
}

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
