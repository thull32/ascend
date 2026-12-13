// Package redeem is the change reviewed in the lesson, after the review:
// store.go, handler.go and handler_test.go concatenated into one file so that
// it compiles on its own.
package redeem

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
)

// The ways a redemption can be refused.
var (
	ErrNotFound = errors.New("redeem: no such code")
	ErrUsedUp   = errors.New("redeem: code has no uses left")
)

// Store keeps discount codes and their redemptions in Postgres.
type Store struct {
	db *sql.DB
}

// NewStore returns a Store backed by db.
func NewStore(db *sql.DB) *Store {
	return &Store{db: db}
}

// Redeem records one use of code by userID. It returns ErrNotFound for an
// unknown code and ErrUsedUp when every use has been taken.
func (s *Store) Redeem(ctx context.Context, code string, userID int64) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("begin redemption of %q: %w", code, err)
	}
	defer tx.Rollback() // does nothing once Commit has succeeded

	// Check and take a use in one statement, so that two concurrent
	// redemptions cannot both see the last use as free.
	res, err := tx.ExecContext(ctx, `UPDATE codes SET uses = uses + 1 WHERE code = $1 AND uses < max_uses`, code)
	if err != nil {
		return fmt.Errorf("take a use of %q: %w", code, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("take a use of %q: %w", code, err)
	}
	if n == 0 {
		return refusal(ctx, tx, code)
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO redemptions (code, user_id) VALUES ($1, $2)`, code, userID); err != nil {
		return fmt.Errorf("record redemption of %q: %w", code, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("commit redemption of %q: %w", code, err)
	}
	return nil
}

// refusal says why no use of code could be taken.
func refusal(ctx context.Context, tx *sql.Tx, code string) error {
	var exists bool
	err := tx.QueryRowContext(ctx, `SELECT EXISTS (SELECT 1 FROM codes WHERE code = $1)`, code).Scan(&exists)
	switch {
	case err != nil:
		return fmt.Errorf("look up %q: %w", code, err)
	case !exists:
		return ErrNotFound
	default:
		return ErrUsedUp
	}
}

// redeemer is the part of the Store that Handler uses.
type redeemer interface {
	Redeem(ctx context.Context, code string, userID int64) error
}

// Handler serves POST /codes/{code}/redeem.
type Handler struct {
	Codes  redeemer
	Notify func(ctx context.Context, code string, userID int64) error
	Log    *slog.Logger
}

// Redeem redeems the code in the path for the user in the body.
func (h *Handler) Redeem(w http.ResponseWriter, r *http.Request) {
	var req struct {
		UserID int64 `json:"user_id"`
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<10)).Decode(&req); err != nil || req.UserID <= 0 {
		http.Error(w, `body must be {"user_id": <positive integer>}`, http.StatusBadRequest)
		return
	}
	code := r.PathValue("code")
	switch err := h.Codes.Redeem(r.Context(), code, req.UserID); {
	case errors.Is(err, ErrNotFound):
		http.Error(w, "no such code", http.StatusNotFound)
		return
	case errors.Is(err, ErrUsedUp):
		http.Error(w, "code has no uses left", http.StatusConflict)
		return
	case err != nil:
		h.Log.ErrorContext(r.Context(), "redeem", "code", code, "err", err)
		http.Error(w, "internal error", http.StatusInternalServerError)
		return
	}
	// The use is committed: a failed notification is logged, not returned.
	if err := h.Notify(r.Context(), code, req.UserID); err != nil {
		h.Log.WarnContext(r.Context(), "notify redemption", "code", code, "err", err)
	}
	w.WriteHeader(http.StatusNoContent)
}

// fakeCodes is an in-memory redeemer that refuses the way Store does.
type fakeCodes struct {
	mu   sync.Mutex
	left map[string]int // uses left, per code
}

func (f *fakeCodes) Redeem(_ context.Context, code string, _ int64) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	n, ok := f.left[code]
	switch {
	case !ok:
		return ErrNotFound
	case n == 0:
		return ErrUsedUp
	}
	f.left[code] = n - 1
	return nil
}

func TestRedeem(t *testing.T) {
	tests := []struct {
		name, code, body string
		wantStatus       int
		wantNotified     int
	}{
		{"redeems", "SPRING", `{"user_id": 7}`, http.StatusNoContent, 1},
		{"unknown-code", "WINTER", `{"user_id": 7}`, http.StatusNotFound, 0},
		{"used-up", "GONE", `{"user_id": 7}`, http.StatusConflict, 0},
		{"no-user", "SPRING", `{"user": 7}`, http.StatusBadRequest, 0},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			var notified int
			h := &Handler{
				Codes:  &fakeCodes{left: map[string]int{"SPRING": 1, "GONE": 0}},
				Notify: func(context.Context, string, int64) error { notified++; return nil },
				Log:    slog.New(slog.DiscardHandler),
			}
			req := httptest.NewRequest(http.MethodPost, "/codes/"+tt.code+"/redeem", strings.NewReader(tt.body))
			req.SetPathValue("code", tt.code)
			rec := httptest.NewRecorder()
			h.Redeem(rec, req)
			if rec.Code != tt.wantStatus {
				t.Errorf("POST /codes/%s/redeem %s: status %d, want %d", tt.code, tt.body, rec.Code, tt.wantStatus)
			}
			if notified != tt.wantNotified {
				t.Errorf("POST /codes/%s/redeem %s: %d notifications, want %d", tt.code, tt.body, notified, tt.wantNotified)
			}
		})
	}
}
