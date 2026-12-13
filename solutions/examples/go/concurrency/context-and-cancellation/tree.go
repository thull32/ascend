// Command tree builds a small tree of contexts and prints every node's Err
// after a child's timeout fires and after the root of the request is cancelled.
package main

import (
	"context"
	"fmt"
	"time"
)

type traceKey struct{}

func main() {
	request, cancelRequest := context.WithCancel(context.Background())
	traced := context.WithValue(request, traceKey{}, "4bf92f35")
	db, cancelDB := context.WithTimeout(traced, 2*time.Second)
	defer cancelDB()
	cache, cancelCache := context.WithTimeout(traced, 50*time.Millisecond)
	defer cancelCache()
	audit := context.WithoutCancel(traced)

	nodes := []struct {
		name string
		ctx  context.Context
	}{{"request", request}, {"traced", traced}, {"db", db}, {"cache", cache}, {"audit", audit}}
	show := func(when string) {
		fmt.Printf("%-26s", when)
		for _, n := range nodes {
			fmt.Printf("  %s=%v", n.name, n.ctx.Err())
		}
		fmt.Println()
	}

	show("start:")
	time.Sleep(60 * time.Millisecond)
	show("cache's 50ms timeout:")
	cancelRequest()
	show("request cancelled:")
	fmt.Println("audit still carries the trace:", audit.Value(traceKey{}))
}
