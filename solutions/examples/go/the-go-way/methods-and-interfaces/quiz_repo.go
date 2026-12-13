package users

import "database/sql"

type User struct{ ID, Email string }

// UserRepository is declared beside its only implementation.
type UserRepository interface {
	ByID(id string) (User, error)
	ByEmail(email string) (User, error)
	Create(u User) error
	Update(u User) error
	Delete(id string) error
}

type postgresRepo struct{ db *sql.DB }

func NewPostgresRepo(db *sql.DB) UserRepository { return &postgresRepo{db: db} }

func (r *postgresRepo) ByID(id string) (User, error)       { return User{ID: id}, nil }
func (r *postgresRepo) ByEmail(email string) (User, error) { return User{Email: email}, nil }
func (r *postgresRepo) Create(u User) error                { return nil }
func (r *postgresRepo) Update(u User) error                { return nil }
func (r *postgresRepo) Delete(id string) error             { return nil }

// ProfileHandler renders a user's profile page.
type ProfileHandler struct {
	Users UserRepository // only ByID is ever called
}
