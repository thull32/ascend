package report

import (
	"cmp"
	"fmt"
	"slices"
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

// Regions returns the distinct regions, sorted.
func Regions(orders []Order) []string {
	regions := make([]string, 0, len(orders))
	for _, o := range orders {
		regions = append(regions, o.Region)
	}
	slices.Sort(regions)
	return slices.Compact(regions)
}

// LargestFirst sorts orders by total, largest first; equal totals by ID.
func LargestFirst(orders []Order) {
	slices.SortFunc(orders, func(a, b Order) int {
		return cmp.Or(cmp.Compare(b.Total, a.Total), cmp.Compare(a.ID, b.ID))
	})
}

// Flagged reports whether the fraud team has flagged the order.
func Flagged(o Order, flagged []int64) bool {
	return slices.Contains(flagged, o.ID)
}

// Announce tells a customer about their order, through any notifier.
func Announce(n Notifier, o Order) error {
	return n.Notify(fmt.Sprintf("order %d: %d.%02d", o.ID, o.Total/100, o.Total%100))
}
