package main

import (
	"context"
	"errors"
	"fmt"
)

func main() {
	ctx, cancel := context.WithCancelCause(context.Background())
	cancel(errors.New("shard 3 down"))
	fmt.Println(ctx.Err(), "|", context.Cause(ctx))
}
