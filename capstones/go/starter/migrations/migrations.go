// Package migrations holds the database schema as numbered SQL files, embedded
// in the binary, and applies the ones a database has not seen.
package migrations

import (
	"context"
	"embed"

	"github.com/jackc/pgx/v5/pgxpool"
)

// files holds the migrations, applied in name order.
//
//go:embed *.sql
var files embed.FS

// Apply applies, in name order and in one transaction, every migration that
// the database has not recorded as applied. It is safe to run from several
// processes at once.
func Apply(ctx context.Context, pool *pgxpool.Pool) error {
	panic("TODO(milestone 3): a table of applied migrations, and an advisory lock so that servers starting together take turns")
}
