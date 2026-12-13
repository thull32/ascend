package users

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
)

// ErrNotFound is returned, wrapped, when no user has the given email.
var ErrNotFound = errors.New("not found")

type User struct{ ID, Email string }

// LookupUser returns the user with the given email. If there is none, the
// error wraps ErrNotFound. Other errors are for humans to read.
func LookupUser(ctx context.Context, db *sql.DB, email string) (User, error) {
	var u User
	err := db.QueryRowContext(ctx, "SELECT id, email FROM users WHERE email = $1", email).Scan(&u.ID, &u.Email)
	if err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return User{}, fmt.Errorf("user %s: %w", email, ErrNotFound) // our sentinel, our promise
		}
		return User{}, fmt.Errorf("lookup user %s: %v", email, err) // text for humans, no promise
	}
	return u, nil
}
