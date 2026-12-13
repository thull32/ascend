package main

import "fmt"

type Stock struct{ Count int }

func main() {
	stock := map[string]Stock{"KB-01": {Count: 4}}
	stock["KB-01"].Count--
	fmt.Println(stock["KB-01"].Count)
}
