package main

import (
	"cmp"
	"fmt"
	"maps"
	"slices"
	"sync"
	"sync/atomic"
)

type Config struct {
	Port    int
	Timeout int
}

type Order struct {
	Region string
	Total  int
}

func main() {
	stock := map[string]int{"pear": 3, "apple": 7, "fig": 0}
	for _, name := range slices.Sorted(maps.Keys(stock)) { // a stable order, every run
		fmt.Print(name, "=", stock[name], " ")
	}
	fmt.Println()

	tiers := []int{100, 500, 1000}
	i, found := slices.BinarySearch(tiers, 250) // where 250 would go
	tiers = slices.Insert(tiers, i, 250)
	fmt.Println(i, found, tiers)

	tags := []string{"sale", "new", "sale", "eu", "new"}
	slices.Sort(tags)
	tags = slices.Compact(tags) // drops adjacent duplicates
	fmt.Println(tags, min(3, 1, 2), max(0.5, 2.5))

	orders := []Order{{"us", 900}, {"eu", 400}, {"us", 1200}, {"eu", 400}}
	slices.SortFunc(orders, func(a, b Order) int {
		return cmp.Or(
			cmp.Compare(a.Region, b.Region), // region ascending, then
			cmp.Compare(b.Total, a.Total),   // total descending
		)
	})
	fmt.Println(orders)

	var flagPort, envPort int               // neither was set
	port := cmp.Or(flagPort, envPort, 8080) // the first that is not the zero value
	load := sync.OnceValue(func() Config {
		fmt.Println("loading config once")
		return Config{Port: port, Timeout: 30}
	})
	var current atomic.Pointer[Config] // no interface{} and no type assertion on Load
	cfg := load()
	current.Store(&cfg)
	fmt.Println(current.Load().Port, load().Timeout)

	clear(stock)
	fmt.Println(len(stock))
}
