// Package search is the review question's benchmark: the index it measures
// is rebuilt on every iteration, so the number is the build, not the lookup.
package search

import (
	"strings"
	"testing"
)

// Index maps a word to the documents that contain it.
type Index map[string][]int

func loadFixture() []string {
	return []string{"go is fun", "rust is fast", "go and rust"}
}

// BuildIndex indexes every word of every document.
func BuildIndex(docs []string) Index {
	idx := Index{}
	for i, d := range docs {
		for w := range strings.FieldsSeq(d) {
			idx[w] = append(idx[w], i)
		}
	}
	return idx
}

// Lookup returns the documents that contain word.
func (idx Index) Lookup(word string) []int { return idx[word] }

func BenchmarkLookup(b *testing.B) {
	for b.Loop() {
		idx := BuildIndex(loadFixture())
		idx.Lookup("go")
	}
}
