package exercise

import (
	"context"
	"fmt"
)

// ctxKey is the type of this package's context keys. It is unexported, so no
// other package can create a key equal to one of these.
type ctxKey int

const (
	requestIDKey ctxKey = iota
	tenantKey
)

// WithRequestID returns a copy of ctx that carries the request ID id.
func WithRequestID(ctx context.Context, id string) context.Context {
	return context.WithValue(ctx, requestIDKey, id)
}

// RequestID returns the request ID that ctx carries, if any.
func RequestID(ctx context.Context) (string, bool) {
	id, ok := ctx.Value(requestIDKey).(string)
	return id, ok
}

// WithTenant returns a copy of ctx that carries the tenant name.
func WithTenant(ctx context.Context, tenant string) context.Context {
	return context.WithValue(ctx, tenantKey, tenant)
}

// Tenant returns the tenant that ctx carries, if any.
func Tenant(ctx context.Context) (string, bool) {
	t, ok := ctx.Value(tenantKey).(string)
	return t, ok
}

// LogPrefix returns the prefix for log lines written on behalf of ctx's
// request: "[req=<id> tenant=<tenant>] ", leaving out what ctx does not carry.
func LogPrefix(ctx context.Context) string {
	id, hasID := RequestID(ctx)
	tenant, hasTenant := Tenant(ctx)
	switch {
	case hasID && hasTenant:
		return fmt.Sprintf("[req=%s tenant=%s] ", id, tenant)
	case hasID:
		return fmt.Sprintf("[req=%s] ", id)
	case hasTenant:
		return fmt.Sprintf("[tenant=%s] ", tenant)
	}
	return ""
}
