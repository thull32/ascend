// aux: counts how often a b.N benchmark runs its setup, against b.Loop; the lesson quotes the log
// Package render (setup cost) runs the same benchmark body with an expensive
// setup, once in the b.N style without ResetTimer and once with b.Loop.
package render

import (
	"fmt"
	"strings"
	"testing"
	"time"
)

type Sample struct {
	Name   string
	Labels string
	Value  float64
}

func Render(samples []Sample) string {
	var b strings.Builder
	for _, s := range samples {
		fmt.Fprintf(&b, "%s{%s} %g\n", s.Name, s.Labels, s.Value)
	}
	return b.String()
}

func samples(n int) []Sample {
	out := make([]Sample, n)
	for i := range out {
		out[i] = Sample{Name: "http_requests_total", Labels: fmt.Sprintf(`route="/items/%d"`, i%50), Value: float64(i)}
	}
	return out
}
func BenchmarkRenderSetupN(b *testing.B) {
	start := time.Now()
	s := samples(100_000) // expensive setup, timed: no ResetTimer
	setup := time.Since(start)
	for i := 0; i < b.N; i++ {
		Render(s[:1000])
	}
	b.Logf("b.N=%d setup=%v", b.N, setup)
}

func BenchmarkRenderSetupLoop(b *testing.B) {
	start := time.Now()
	s := samples(100_000)
	setup := time.Since(start)
	n := 0
	for b.Loop() {
		Render(s[:1000])
		n++
	}
	b.Logf("iterations=%d setup=%v", n, setup)
}
