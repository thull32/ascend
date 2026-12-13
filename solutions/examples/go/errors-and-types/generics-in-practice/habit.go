package report

import (
	"fmt"
	"sort"
)

type Order struct {
	ID       int64
	Customer string
	Region   string
	Total    int // cents
}

type Notifier interface {
	Notify(msg string) error
}

func containsString(xs []string, s string) bool {
	for _, x := range xs {
		if x == s {
			return true
		}
	}
	return false
}

func containsInt64(xs []int64, n int64) bool {
	for _, x := range xs {
		if x == n {
			return true
		}
	}
	return false
}

// Regions returns the distinct regions, sorted.
func Regions(orders []Order) []string {
	var out []string
	for _, o := range orders {
		if !containsString(out, o.Region) {
			out = append(out, o.Region)
		}
	}
	sort.Strings(out)
	return out
}

// LargestFirst sorts orders by total, largest first.
func LargestFirst(orders []Order) {
	sort.Slice(orders, func(i, j int) bool { return orders[i].Total > orders[j].Total })
}

// Flagged reports whether the fraud team has flagged the order.
func Flagged(o Order, flagged []int64) bool {
	return containsInt64(flagged, o.ID)
}

// Announce tells a customer about their order, through any notifier.
func Announce[N Notifier](n N, o Order) error {
	return n.Notify(fmt.Sprintf("order %d: %d.%02d", o.ID, o.Total/100, o.Total%100))
}
