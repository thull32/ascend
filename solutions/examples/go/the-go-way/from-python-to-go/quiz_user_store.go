package users

import "database/sql"

type User struct {
	ID    string
	Email string
}

// UserStore is declared here so that callers can mock it.
type UserStore interface {
	GetUser(id string) (*User, error)
}

type userStore struct{ db *sql.DB }

func NewUserStore(db *sql.DB) UserStore {
	return &userStore{db: db}
}

func (s *userStore) GetUser(id string) (*User, error) {
	u := &User{ID: id}
	err := s.db.QueryRow("SELECT email FROM users WHERE id = $1", id).Scan(&u.Email)
	return u, err
}
