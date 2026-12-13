// Command habit is the lesson's opening: a settings loader written the way a
// Python engineer writes their first month of Go, and what it prints.
package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net/http"
	"os"
)

var ErrNotFound = errors.New("not found")

type Settings struct {
	Theme string `json:"theme"`
}

type Store struct {
	rows map[string][]byte
}

func (s *Store) Get(userID string) ([]byte, error) {
	raw, ok := s.rows[userID]
	if !ok {
		return nil, ErrNotFound
	}
	return raw, nil
}

func LoadSettings(s *Store, userID string) (Settings, error) {
	raw, err := s.Get(userID)
	if err != nil {
		log.Printf("Failed to load settings for %s: %v", userID, err)
		return Settings{}, fmt.Errorf("Failed to load settings: %v", err)
	} else {
		var st Settings
		if err := json.Unmarshal(raw, &st); err != nil {
			log.Printf("Failed to decode settings: %v", err)
			return Settings{}, err
		}
		return st, nil
	}
}

func SettingsStatus(s *Store, userID string) int {
	_, err := LoadSettings(s, userID)
	if err == ErrNotFound {
		return http.StatusNotFound
	}
	if err != nil {
		log.Printf("Request failed: %v", err)
		return http.StatusInternalServerError
	}
	return http.StatusOK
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
}
