package exercise

import (
	"slices"
	"strings"
)

// GroupByDomain groups email addresses by domain, keeping their order.
func GroupByDomain(emails []string) map[string][]string {
	groups := make(map[string][]string)
	for _, email := range emails {
		_, domain, _ := strings.Cut(email, "@")
		groups[domain] = append(groups[domain], email)
	}
	return groups
}

// CountWords counts the words in text, ignoring case.
func CountWords(text string) map[string]int {
	counts := make(map[string]int)
	for _, word := range strings.Fields(strings.ToLower(text)) {
		counts[word]++
	}
	return counts
}

// Unique returns xs without repeats, keeping each first occurrence in order.
func Unique(xs []string) []string {
	seen := make(map[string]bool)
	var result []string
	for _, x := range xs {
		if !seen[x] {
			seen[x] = true
			result = append(result, x)
		}
	}
	return result
}

// Concat returns a new slice holding the elements of a followed by those
// of b. It never writes to a's or b's backing arrays.
func Concat(a, b []string) []string {
	return slices.Concat(a, b)
}

// Forget deletes keys from m.
func Forget(m map[string]int, keys []string) {
	for _, k := range keys {
		delete(m, k)
	}
}
