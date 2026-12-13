package main

import (
	"context"
	"fmt"
)

type key string

func main() {
	ctx := context.WithValue(context.Background(), key("user"), "alice")
	fmt.Println(ctx.Value("user"), ctx.Value(key("user")))
}
