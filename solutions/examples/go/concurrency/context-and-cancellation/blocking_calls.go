// Command blocking_calls shows the context-aware form of the three blocking
// calls a service makes most: a database query, an HTTP request and a dial.
package main

import (
	"context"
	"database/sql"
	"fmt"
	"io"
	"net"
	"net/http"
)

type Profile struct {
	Name   string
	Avatar []byte
}

func loadProfile(ctx context.Context, db *sql.DB, client *http.Client, id string) (Profile, error) {
	var p Profile
	err := db.QueryRowContext(ctx, "SELECT name FROM users WHERE id = $1", id).Scan(&p.Name)
	if err != nil {
		return Profile{}, fmt.Errorf("load profile %s: %w", id, err)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://avatars.internal/"+id, nil)
	if err != nil {
		return Profile{}, err
	}
	resp, err := client.Do(req)
	if err != nil {
		return Profile{}, fmt.Errorf("load avatar %s: %w", id, err)
	}
	defer resp.Body.Close()
	p.Avatar, err = io.ReadAll(resp.Body) // the body read is bounded by ctx too
	return p, err
}

func dialCache(ctx context.Context, addr string) (net.Conn, error) {
	var d net.Dialer
	return d.DialContext(ctx, "tcp", addr)
}

func main() {
	_, _ = loadProfile, dialCache
}
