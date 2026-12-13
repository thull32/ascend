// Package latency shows a benchmark that measures nothing: with a b.N loop
// the compiler inlines bucket, sees its result unused and deletes the work.
package latency

import (
	"math/bits"
	"testing"
)

// bucket maps a latency in microseconds to a histogram bucket index.
func bucket(us uint64) int {
	if us == 0 {
		return 0
	}
	return min(bits.Len64(us), 20)
}

var input uint64 = 12345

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
