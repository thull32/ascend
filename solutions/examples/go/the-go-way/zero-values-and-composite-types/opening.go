package main

import "fmt"

type Limits struct {
	PerRoute map[string]int
	Blocked  []string
}

func NewLimits() Limits {
	return Limits{PerRoute: map[string]int{}, Blocked: []string{}}
}

// withBlocked returns a copy of l that also blocks route.
func withBlocked(l Limits, route string) Limits {
	l.Blocked = append(l.Blocked, route)
	return l
}

func main() {
	base := NewLimits()
	for _, r := range []string{"/admin", "/debug", "/metrics"} {
		base = withBlocked(base, r)
	}
	tenantA := withBlocked(base, "/export")
	tenantB := withBlocked(base, "/billing")
	fmt.Println("tenant A blocks:", tenantA.Blocked)
	fmt.Println("tenant B blocks:", tenantB.Blocked)
}
