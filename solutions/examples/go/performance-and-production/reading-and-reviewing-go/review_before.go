// Package redeem is the change reviewed in the lesson, as its author first
// wrote it: store.go, handler.go and handler_test.go concatenated into one
// file so that it compiles on its own. The review comments are in the lesson.
package redeem

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"
)

// CodeStore is the interface for the code store.
type CodeStore interface {
	GetCode(code string) (*Code, error)
	Redeem(code string, userId int64) error
}

type Code struct {
	Code    string
	MaxUses int
	Uses    int
}

type PostgresStore struct {
	db  *sql.DB
	ctx context.Context
}

func NewPostgresStore(db *sql.DB) CodeStore {
	return &PostgresStore{db: db, ctx: context.Background()}
}

func (self *PostgresStore) GetCode(code string) (*Code, error) {
	c := &Code{}
	err := self.db.QueryRowContext(self.ctx, `SELECT code, max_uses, uses FROM codes WHERE code = $1`, code).Scan(&c.Code, &c.MaxUses, &c.Uses)
	if err != nil {
		return nil, fmt.Errorf("Failed to get code: %v", err)
	}
	return c, nil
}

func (self *PostgresStore) Redeem(code string, userId int64) error {
	c, err := self.GetCode(code)
	if err != nil {
		return err
	}
	if c.Uses >= c.MaxUses {
		return errors.New("Code used up.")
	}
	_, err = self.db.ExecContext(self.ctx, `UPDATE codes SET uses = $1 WHERE code = $2`, c.Uses+1, code)
	if err != nil {
		return err
	}
	_, err = self.db.ExecContext(self.ctx, `INSERT INTO redemptions (code, user_id) VALUES ($1, $2)`, code, userId)
	return err
}

type Handler struct {
	Store  CodeStore
	Notify func(code string, userId int64) error
}

func (h *Handler) RedeemHandler(w http.ResponseWriter, r *http.Request) {
	var req struct {
		UserId int64 `json:"user_id"`
	}
	json.NewDecoder(r.Body).Decode(&req)
	code := r.PathValue("code")
	err := h.Store.Redeem(code, req.UserId)
	if err == sql.ErrNoRows {
		http.Error(w, "no such code", http.StatusNotFound)
		return
	} else if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)
		return
	} else {
		go h.Notify(code, req.UserId)
		w.WriteHeader(http.StatusNoContent)
	}
}

type fakeStore struct {
	mu    sync.Mutex
	codes map[string]*Code
}

func (f fakeStore) GetCode(code string) (*Code, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.codes[code], nil
}

func (f fakeStore) Redeem(code string, userId int64) error {
	c, _ := f.GetCode(code)
	c.Uses++
	return nil
}

func TestRedeem(t *testing.T) {
	store := fakeStore{codes: map[string]*Code{"SPRING": {Code: "SPRING", MaxUses: 1}}}
	notified := false
	h := &Handler{Store: store, Notify: func(string, int64) error { notified = true; return nil }}
	req := httptest.NewRequest("POST", "/codes/SPRING/redeem", strings.NewReader(`{"user_id": 7}`))
	req.SetPathValue("code", "SPRING")
	rec := httptest.NewRecorder()
	h.RedeemHandler(rec, req)
	time.Sleep(100 * time.Millisecond) // wait for the notification
	assertEqual(t, 204, rec.Code)
	assertEqual(t, true, notified)
}

func assertEqual(t *testing.T, want, got any) {
	if !reflect.DeepEqual(want, got) {
		t.Fatalf("expected %v but got %v", want, got)
	}
}
