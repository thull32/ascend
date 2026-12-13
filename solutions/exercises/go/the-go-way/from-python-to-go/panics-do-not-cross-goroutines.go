package exercise

import (
	"errors"
	"sync"
)

// ErrNotFound is what a lookup returns, wrapped, for an unknown ID.
var ErrNotFound = errors.New("not found")

// An Account is what the directory service knows about a customer.
type Account struct {
	ID    string
	Email string
}

// A Directory looks accounts up in a remote service.
type Directory struct {
	// Lookup fetches one account. In production it is a network call.
	Lookup func(id string) (Account, error)
}

// Email returns the email address of the account with the given ID.
func (d *Directory) Email(id string) (string, error) {
	a, err := d.Lookup(id)
	if err != nil {
		return "", err
	}
	return a.Email, nil
}

// Emails returns the email addresses of the accounts in ids, in the same
// order, looking them up concurrently. If any lookup fails, it returns nil
// and the error of the first ID in ids whose lookup failed.
func (d *Directory) Emails(ids []string) ([]string, error) {
	emails := make([]string, len(ids))
	errs := make([]error, len(ids))
	var wg sync.WaitGroup
	for i, id := range ids {
		wg.Go(func() {
			a, err := d.Lookup(id)
			emails[i], errs[i] = a.Email, err
		})
	}
	wg.Wait()
	for _, err := range errs {
		if err != nil {
			return nil, err
		}
	}
	return emails, nil
}
