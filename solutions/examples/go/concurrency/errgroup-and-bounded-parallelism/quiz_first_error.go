package main

import (
	"errors"
	"fmt"
	"time"

	"golang.org/x/sync/errgroup"
)

func main() {
	var g errgroup.Group
	g.Go(func() error {
		time.Sleep(20 * time.Millisecond)
		return errors.New("slow failure")
	})
	g.Go(func() error {
		time.Sleep(10 * time.Millisecond)
		return errors.New("fast failure")
	})
	g.Go(func() error { return nil })
	fmt.Println(g.Wait())
}
