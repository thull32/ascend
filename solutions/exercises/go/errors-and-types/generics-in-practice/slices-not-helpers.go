package exercise

import (
	"cmp"
	"slices"
)

// Order is one order in the daily report.
type Order struct {
	ID       int64
	Customer string
	Region   string
	Total    int     // cents
	SKUs     []int64 // the products ordered
	Tags     []string
}

// unique returns xs without repeats, in first-seen order. It is written once
// because the code is the same for every element type.
func unique[T comparable](xs []T) []T {
	seen := make(map[T]struct{}, len(xs))
	out := make([]T, 0, len(xs))
	for _, x := range xs {
		if _, ok := seen[x]; !ok {
			seen[x] = struct{}{}
			out = append(out, x)
		}
	}
	return out
}

// Regions returns the distinct regions in the report, sorted.
func Regions(orders []Order) []string {
	regions := make([]string, 0, len(orders))
	for _, o := range orders {
		regions = append(regions, o.Region)
	}
	slices.Sort(regions)
	return slices.Compact(regions)
}

// Customers returns each customer once, in the order of their first order.
func Customers(orders []Order) []string {
	names := make([]string, 0, len(orders))
	for _, o := range orders {
		names = append(names, o.Customer)
	}
	return unique(names)
}

// SKUs returns each product once, in the order it was first ordered.
func SKUs(orders []Order) []int64 {
	var skus []int64
	for _, o := range orders {
		skus = append(skus, o.SKUs...)
	}
	return unique(skus)
}

// HasTag reports whether the order carries the tag.
func HasTag(o Order, tag string) bool {
	return slices.Contains(o.Tags, tag)
}

// Flagged returns the orders whose IDs the fraud team has flagged, in report order.
func Flagged(orders []Order, flagged []int64) []Order {
	var out []Order
	for _, o := range orders {
		if slices.Contains(flagged, o.ID) {
			out = append(out, o)
		}
	}
	return out
}

// LargestFirst returns a copy of the orders sorted by total, largest first;
// orders with equal totals are sorted by ID.
func LargestFirst(orders []Order) []Order {
	out := slices.Clone(orders)
	slices.SortFunc(out, func(a, b Order) int {
		return cmp.Or(cmp.Compare(b.Total, a.Total), cmp.Compare(a.ID, b.ID))
	})
	return out
}
