// Command secret_leak prints a struct holding a half-redacted secret every
// way a Go service prints things, to show which paths call String.
package main

import (
	"fmt"
	"log/slog"
	"os"
)

// Password redacts itself when formatted with %v or %s, and nowhere else.
type Password string

func (Password) String() string { return "[REDACTED]" }

type DB struct {
	User     string
	Password Password
}

func main() {
	db := DB{User: "orders", Password: "hunter2"}
	fmt.Printf("%%v  %v\n", db)
	fmt.Printf("%%#v %#v\n", db)
	slog.New(slog.NewTextHandler(os.Stdout, nil)).Info("connecting", "db", db)
	slog.New(slog.NewJSONHandler(os.Stdout, nil)).Info("connecting", "db", db)
}
