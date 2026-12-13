// Command idiom is the lesson's opening rewritten: wrap with %w and context,
// compare with errors.Is, and log once at the boundary.
package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net/http"
	"os"
)

// ErrNotFound is returned, wrapped, when a user has no stored settings.
var ErrNotFound = errors.New("not found")

type Settings struct {
	Theme string `json:"theme"`
}

type Store struct {
	rows map[string][]byte
}

// Get returns the raw settings of a user. Its errors name the user.
func (s *Store) Get(userID string) ([]byte, error) {
	raw, ok := s.rows[userID]
	if !ok {
		return nil, fmt.Errorf("user %s: %w", userID, ErrNotFound)
	}
	return raw, nil
}

func LoadSettings(s *Store, userID string) (Settings, error) {
	raw, err := s.Get(userID)
	if err != nil {
		return Settings{}, fmt.Errorf("load settings: %w", err)
	}
	var st Settings
	if err := json.Unmarshal(raw, &st); err != nil {
		return Settings{}, fmt.Errorf("decode settings of %s: %w", userID, err)
	}
	return st, nil
}

// SettingsStatus is the boundary: it decides, and it is the only place that logs.
func SettingsStatus(s *Store, userID string) int {
	_, err := LoadSettings(s, userID)
	switch {
	case err == nil:
		return http.StatusOK
	case errors.Is(err, ErrNotFound):
		return http.StatusNotFound
	default:
		log.Printf("settings request: %v", err)
		return http.StatusInternalServerError
	}
}

func main() {
	log.SetFlags(0)
	log.SetOutput(os.Stdout)
	s := &Store{rows: map[string][]byte{
		"u-1": []byte(`{"theme":"dark"}`),
		"u-7": []byte(`{"theme":`),
	}}
	for _, id := range []string{"u-1", "u-404", "u-7"} {
		fmt.Println(id, "->", SettingsStatus(s, id))
	}
	_, err := LoadSettings(s, "u-404")
	for e := err; e != nil; e = errors.Unwrap(e) {
		fmt.Printf("%-24T %q\n", e, e.Error())
	}
}
