// Command shapes shows the three shapes of error a package can return, and a
// custom Is method that lets a typed error answer for a sentinel.
package main

import (
	"context"
	"errors"
	"fmt"
	"time"
)

// Sentinel: a value callers compare against with errors.Is. Part of the API forever.
var ErrUnavailable = errors.New("service unavailable")

// Typed: carries data the caller acts on. Callers extract it with errors.As.
type RateLimitError struct {
	RetryAfter time.Duration
}

func (e *RateLimitError) Error() string {
	return fmt.Sprintf("rate limited: retry after %v", e.RetryAfter)
}

// Is lets errors.Is(err, ErrUnavailable) match a rate limit too: callers that
// only care whether to back off need not know the type.
func (e *RateLimitError) Is(target error) bool { return target == ErrUnavailable }

// Opaque, checked by behaviour: the caller asks a question through an
// interface and never names the type that answers it.
func IsTimeout(err error) bool {
	var t interface{ Timeout() bool }
	return errors.As(err, &t) && t.Timeout()
}

func main() {
	err := fmt.Errorf("fetch prices: %w", &RateLimitError{RetryAfter: 2 * time.Second})
	fmt.Println(errors.Is(err, ErrUnavailable))
	if rl, ok := errors.AsType[*RateLimitError](err); ok {
		fmt.Println("back off for", rl.RetryAfter)
	}

	ctx, cancel := context.WithTimeout(context.Background(), time.Millisecond)
	defer cancel()
	<-ctx.Done()
	fmt.Println(IsTimeout(fmt.Errorf("fetch prices: %w", ctx.Err())), IsTimeout(err))
}
