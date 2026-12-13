package main

import (
	"log/slog"
	"os"
)

type Token string

func (Token) String() string { return "[REDACTED]" }

type Client struct {
	Name  string
	Token Token
}

func main() {
	c := Client{Name: "billing", Token: "tok_live_51H"}
	slog.New(slog.NewJSONHandler(os.Stdout, nil)).Info("client", "c", c)
}
