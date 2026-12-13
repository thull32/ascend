package users

import (
	"context"
	"database/sql"
	"fmt"
)

type User struct{ ID, Email string }

// LookupUser returns the user with the given email.
func LookupUser(ctx context.Context, db *sql.DB, email string) (User, error) {
	var u User
	err := db.QueryRowContext(ctx, "SELECT id, email FROM users WHERE email = $1", email).Scan(&u.ID, &u.Email)
	if err != nil {
		return User{}, fmt.Errorf("lookup user %s: %w", email, err)
	}
	return u, nil
}
