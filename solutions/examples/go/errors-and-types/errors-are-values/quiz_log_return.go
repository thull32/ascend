package billing

import (
	"context"
	"fmt"
	"log/slog"
)

type Invoice struct{ ID string }

type Gateway interface {
	Charge(ctx context.Context, inv Invoice) error
}

func Charge(ctx context.Context, gw Gateway, inv Invoice) error {
	if err := gw.Charge(ctx, inv); err != nil {
		slog.Error("Failed to charge invoice", "invoice", inv.ID, "err", err)
		return fmt.Errorf("Failed to charge invoice %s: %w", inv.ID, err)
	}
	return nil
}
