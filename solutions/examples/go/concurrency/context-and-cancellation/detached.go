// Command detached shows the three contexts a handler can give work that must
// outlive the request: r.Context(), cancelled when the handler returns;
// context.Background(), which loses the request's values; and
// context.WithoutCancel, which keeps them and drops the cancellation.
package main

import (
	"context"
	"fmt"
	"net/http"
	"time"
)

type traceKey struct{}

// writeAudit stands in for a write that honours its context and takes 50ms.
func writeAudit(ctx context.Context, event string) error {
	trace, _ := ctx.Value(traceKey{}).(string)
	select {
	case <-time.After(50 * time.Millisecond):
		fmt.Printf("  audit %q written, trace %q\n", event, trace)
		return nil
	case <-ctx.Done():
		fmt.Printf("  audit %q lost, trace %q: %v\n", event, trace, ctx.Err())
		return ctx.Err()
	}
}

func handler(variant string, done chan<- struct{}) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		ctx := context.WithValue(r.Context(), traceKey{}, "4bf92f35")
		switch variant {
		case "r.Context()":
			go func() {
				defer close(done)
				writeAudit(ctx, "export")
			}()
		case "context.Background()":
			go func() {
				defer close(done)
				writeAudit(context.Background(), "export")
			}()
		case "context.WithoutCancel":
			go func() {
				defer close(done)
				ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 2*time.Second)
				defer cancel()
				writeAudit(ctx, "export")
			}()
		}
		fmt.Fprintln(w, "exported") // the handler returns at once
	}
}

func main() {
	for i, variant := range []string{"r.Context()", "context.Background()", "context.WithoutCancel"} {
		done := make(chan struct{})
		addr := fmt.Sprintf("127.0.0.1:%d", 47314+i)
		srv := &http.Server{Addr: addr, Handler: handler(variant, done)}
		go srv.ListenAndServe()
		time.Sleep(50 * time.Millisecond)
		fmt.Println(variant + ":")
		resp, err := http.Get("http://" + addr + "/")
		if err == nil {
			resp.Body.Close()
		}
		<-done
		srv.Close()
	}
}
