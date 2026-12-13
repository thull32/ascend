// Command values stores a request-scoped value under an unexported key type
// and reads it back through typed accessors, as the context package's
// documentation recommends.
package main

import (
	"context"
	"fmt"
)

// ctxKey is unexported: no other package can make a key equal to these.
type ctxKey int

const requestIDKey ctxKey = 0

// WithRequestID returns a copy of ctx that carries id.
func WithRequestID(ctx context.Context, id string) context.Context {
	return context.WithValue(ctx, requestIDKey, id)
}

// RequestID returns the request ID ctx carries, if any.
func RequestID(ctx context.Context) (string, bool) {
	id, ok := ctx.Value(requestIDKey).(string)
	return id, ok
}

func main() {
	ctx := WithRequestID(context.Background(), "r-7f3a")
	fmt.Println(RequestID(ctx))
	fmt.Println(ctx.Value("requestID")) // a string key from elsewhere does not collide
}
