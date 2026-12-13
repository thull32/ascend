package main

import (
	"fmt"
	"time"
)

func start() {
	defer func() {
		if p := recover(); p != nil {
			fmt.Println("recovered:", p)
		}
	}()
	go func() { panic("boom") }()
	time.Sleep(10 * time.Millisecond)
}

func main() {
	start()
	fmt.Println("still running")
}
