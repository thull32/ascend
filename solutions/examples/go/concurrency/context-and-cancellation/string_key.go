// aux: staticcheck's SA1029 on a string context key
package main

import (
	"context"
	"fmt"
)

func main() {
	ctx := context.WithValue(context.Background(), "requestID", "r-7f3a")
	fmt.Println(ctx.Value("requestID"))
}
