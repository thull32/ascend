package job_test

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"

	"example.com/jobq/internal/job"
)

// checkField reports a mismatch between err and the field it should blame:
// wantField "" means err should be nil.
func checkField(err error, wantField string) string {
	if wantField == "" {
		if err != nil {
			return "unexpected error " + err.Error()
		}
		return ""
	}
	verr, ok := errors.AsType[*job.ValidationError](err)
	switch {
	case !ok:
		return "got error " + errorString(err) + ", want a *job.ValidationError for " + wantField
	case verr.Field != wantField:
		return "error blames " + verr.Field + ", want " + wantField
	case verr.Reason == "":
		return "error has no reason"
	}
	return ""
}

func errorString(err error) string {
	if err == nil {
		return "<nil>"
	}
	return err.Error()
}

func TestSpecValidate(t *testing.T) {
	valid := job.Spec{Queue: "emails", Payload: json.RawMessage(`{"a":1}`), MaxAttempts: 5}
	tests := []struct {
		name      string
		edit      func(*job.Spec)
		wantField string
	}{
		{name: "valid", edit: func(*job.Spec) {}},
		{name: "payload with leading space", edit: func(s *job.Spec) { s.Payload = json.RawMessage(" \n{}") }},
		{name: "limits", edit: func(s *job.Spec) { s.MaxAttempts, s.Priority = 20, -100 }},
		{name: "other limits", edit: func(s *job.Spec) { s.MaxAttempts, s.Priority = 1, 100 }},
		{name: "idempotency key", edit: func(s *job.Spec) { s.IdempotencyKey = strings.Repeat("~", 128) }},
		{name: "bad queue", edit: func(s *job.Spec) { s.Queue = "Emails" }, wantField: "queue"},
		{name: "no payload", edit: func(s *job.Spec) { s.Payload = nil }, wantField: "payload"},
		{name: "null payload", edit: func(s *job.Spec) { s.Payload = json.RawMessage("null") }, wantField: "payload"},
		{name: "array payload", edit: func(s *job.Spec) { s.Payload = json.RawMessage("[{}]") }, wantField: "payload"},
		{name: "string payload", edit: func(s *job.Spec) { s.Payload = json.RawMessage(`"{}"`) }, wantField: "payload"},
		{name: "zero max_attempts", edit: func(s *job.Spec) { s.MaxAttempts = 0 }, wantField: "max_attempts"},
		{name: "max_attempts too high", edit: func(s *job.Spec) { s.MaxAttempts = 21 }, wantField: "max_attempts"},
		{name: "priority too low", edit: func(s *job.Spec) { s.Priority = -101 }, wantField: "priority"},
		{name: "priority too high", edit: func(s *job.Spec) { s.Priority = 101 }, wantField: "priority"},
		{name: "long idempotency key", edit: func(s *job.Spec) { s.IdempotencyKey = strings.Repeat("k", 129) }, wantField: "Idempotency-Key"},
		{name: "idempotency key with a space", edit: func(s *job.Spec) { s.IdempotencyKey = "a b" }, wantField: "Idempotency-Key"},
		{name: "idempotency key with non-ASCII", edit: func(s *job.Spec) { s.IdempotencyKey = "clé" }, wantField: "Idempotency-Key"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			spec := valid
			tt.edit(&spec)
			if problem := checkField(spec.Validate(), tt.wantField); problem != "" {
				t.Errorf("%+v.Validate(): %s", spec, problem)
			}
		})
	}
}

func TestValidateQueue(t *testing.T) {
	tests := []struct {
		name  string
		valid bool
	}{
		{"emails", true},
		{"0", true},
		{"a_b-c9", true},
		{strings.Repeat("q", 63), true},
		{"", false},
		{strings.Repeat("q", 64), false},
		{"Emails", false},
		{"-emails", false},
		{"_emails", false},
		{"e.mails", false},
		{"e mails", false},
		{"émails", false},
		{"emails\n", false},
	}
	for _, tt := range tests {
		err := job.ValidateQueue(tt.name)
		if got := err == nil; got != tt.valid {
			t.Errorf("ValidateQueue(%q) = %v, want valid %v", tt.name, err, tt.valid)
		}
	}
}

func TestValidateRequestMembers(t *testing.T) {
	tests := []struct {
		name      string
		err       error
		wantField string
	}{
		{name: "worker", err: job.ValidateWorker("w1")},
		{name: "longest worker", err: job.ValidateWorker(strings.Repeat("w", 128))},
		{name: "empty worker", err: job.ValidateWorker(""), wantField: "worker"},
		{name: "long worker", err: job.ValidateWorker(strings.Repeat("w", 129)), wantField: "worker"},
		{name: "limit 1", err: job.ValidateLimit(1)},
		{name: "limit 100", err: job.ValidateLimit(100)},
		{name: "limit 0", err: job.ValidateLimit(0), wantField: "limit"},
		{name: "limit 101", err: job.ValidateLimit(101), wantField: "limit"},
		{name: "lease 1s", err: job.ValidateLease(1)},
		{name: "lease 1h", err: job.ValidateLease(3600)},
		{name: "lease 0", err: job.ValidateLease(0), wantField: "lease_seconds"},
		{name: "lease over 1h", err: job.ValidateLease(3601), wantField: "lease_seconds"},
		{name: "failure", err: job.ValidateFailure("boom")},
		{name: "empty failure", err: job.ValidateFailure(""), wantField: "error"},
	}
	for _, tt := range tests {
		if problem := checkField(tt.err, tt.wantField); problem != "" {
			t.Errorf("%s: %s", tt.name, problem)
		}
	}
}
