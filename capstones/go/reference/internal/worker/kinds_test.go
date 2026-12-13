package worker

import (
	"context"
	"encoding/json"
	"errors"
	"testing"
	"time"
)

func TestHandle(t *testing.T) {
	tests := []struct {
		name          string
		payload       string
		attempt       int
		want          string // the result as JSON, if the job succeeds
		wantErr       bool
		wantPermanent bool
	}{
		{name: "echo", payload: `{"kind":"echo","value":{"a":[1,"b"]}}`, want: `{"a":[1,"b"]}`},
		{name: "echo nothing", payload: `{"kind":"echo"}`, want: ``},
		{name: "echo with extra members", payload: `{"kind":"echo","value":1,"note":"x"}`, want: `1`},
		{name: "fail", payload: `{"kind":"fail","error":"printer on fire"}`, wantErr: true},
		{name: "fail without error", payload: `{"kind":"fail"}`, wantErr: true, wantPermanent: true},
		{name: "flaky, too early", payload: `{"kind":"flaky","succeed_on":3}`, attempt: 2, wantErr: true},
		{name: "flaky, in time", payload: `{"kind":"flaky","succeed_on":3}`, attempt: 3, want: `{"attempt":3}`},
		{name: "flaky, bad succeed_on", payload: `{"kind":"flaky","succeed_on":0}`, attempt: 1, wantErr: true, wantPermanent: true},
		{name: "sleep, negative", payload: `{"kind":"sleep","ms":-1}`, wantErr: true, wantPermanent: true},
		{name: "sleep, not a number", payload: `{"kind":"sleep","ms":"1"}`, wantErr: true, wantPermanent: true},
		{name: "unknown kind", payload: `{"kind":"resize"}`, wantErr: true, wantPermanent: true},
		{name: "no kind", payload: `{}`, wantErr: true, wantPermanent: true},
		{name: "kind not a string", payload: `{"kind":7}`, wantErr: true, wantPermanent: true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			result, err := handle(t.Context(), claimedJob{ID: "j", Attempt: tt.attempt, Payload: json.RawMessage(tt.payload)})
			if (err != nil) != tt.wantErr {
				t.Fatalf("handle(%s) error = %v, want error: %v", tt.payload, err, tt.wantErr)
			}
			if _, permanent := errors.AsType[*permanentError](err); permanent != tt.wantPermanent {
				t.Errorf("handle(%s) error %v: permanent = %v, want %v", tt.payload, err, permanent, tt.wantPermanent)
			}
			if err == nil && string(result) != tt.want {
				t.Errorf("handle(%s) = %s, want %s", tt.payload, result, tt.want)
			}
		})
	}
}

func TestSleepHonoursCancellation(t *testing.T) {
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Millisecond)
	defer cancel()
	start := time.Now()
	_, err := handle(ctx, claimedJob{Payload: json.RawMessage(`{"kind":"sleep","ms":60000}`)})
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Errorf("sleep cancelled: error = %v, want %v", err, context.DeadlineExceeded)
	}
	if took := time.Since(start); took > 5*time.Second {
		t.Errorf("a cancelled sleep took %v to return", took)
	}
}
