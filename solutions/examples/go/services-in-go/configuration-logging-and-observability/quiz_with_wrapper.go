package main

import (
	"context"
	"log/slog"
	"os"
)

type regionHandler struct{ slog.Handler }

func (h regionHandler) Handle(ctx context.Context, r slog.Record) error {
	r.AddAttrs(slog.String("region", "eu-west-1"))
	return h.Handler.Handle(ctx, r)
}

func main() {
	log := slog.New(regionHandler{slog.NewTextHandler(os.Stdout, nil)})
	log.Info("a")
	log.With("order_id", 7).Info("b")
}
