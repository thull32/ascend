// Command port is the first-month Go port of the lesson's Python accounts
// module: it compiles, its scenario prints the right answers, and it reads
// as Python. main runs the scenario and measures the two hot paths.
package main

import (
	"fmt"
	"maps"
	"slices"
	"testing"
)

// AccountInterface is what every kind of account can do.
type AccountInterface interface {
	GetAccountId() string
	GetEmail() string
	SetEmail(email string)
	IsActive() bool
	SetActive(active bool)
	MonthlyFeeCents() int
}

// BaseAccount holds what every account has, like the Python base class.
type BaseAccount struct {
	accountId string
	email     string
	active    bool
}

func NewBaseAccount(accountId, email string) BaseAccount {
	return BaseAccount{accountId: accountId, email: email, active: true}
}

func (this *BaseAccount) GetAccountId() string  { return this.accountId }
func (this *BaseAccount) GetEmail() string      { return this.email }
func (this *BaseAccount) SetEmail(email string) { this.email = email }
func (this *BaseAccount) IsActive() bool        { return this.active }
func (this *BaseAccount) SetActive(active bool) { this.active = active }

// MonthlyFeeCents is "abstract": every subclass must override it.
func (this *BaseAccount) MonthlyFeeCents() int { panic("not implemented") }

type FreeAccount struct {
	BaseAccount
}

func NewFreeAccount(accountId, email string) *FreeAccount {
	return &FreeAccount{BaseAccount: NewBaseAccount(accountId, email)}
}

func (this *FreeAccount) MonthlyFeeCents() int { return 0 }

type TeamAccount struct {
	BaseAccount
	seats int
}

func NewTeamAccount(accountId, email string, seats int) *TeamAccount {
	return &TeamAccount{BaseAccount: NewBaseAccount(accountId, email), seats: seats}
}

func (this *TeamAccount) GetSeats() int        { return this.seats }
func (this *TeamAccount) MonthlyFeeCents() int { return 1200 * this.seats }

type AccountNotFoundError struct {
	AccountId string
}

func (this AccountNotFoundError) Error() string {
	return fmt.Sprintf("account %s not found", this.AccountId)
}

// AccountRepository is declared up front, "so that it can be mocked".
type AccountRepository interface {
	Add(account AccountInterface)
	Get(accountId string) AccountInterface
	MonthlyRevenueCents() int
	ActiveEmails() []string
}

type InMemoryAccountRepository struct {
	accounts map[string]AccountInterface
}

func NewInMemoryAccountRepository() AccountRepository {
	return &InMemoryAccountRepository{accounts: map[string]AccountInterface{}}
}

func (this *InMemoryAccountRepository) Add(account AccountInterface) {
	this.accounts[account.GetAccountId()] = account
}

// Get panics with AccountNotFoundError, as the Python raised AccountNotFound.
func (this *InMemoryAccountRepository) Get(accountId string) AccountInterface {
	account, ok := this.accounts[accountId]
	if !ok {
		panic(AccountNotFoundError{AccountId: accountId})
	}
	return account
}

func (this *InMemoryAccountRepository) MonthlyRevenueCents() int {
	return Sum(Map(Filter(slices.Collect(maps.Values(this.accounts)), AccountInterface.IsActive), AccountInterface.MonthlyFeeCents))
}

func (this *InMemoryAccountRepository) ActiveEmails() []string {
	return slices.Sorted(slices.Values(Map(Filter(slices.Collect(maps.Values(this.accounts)), AccountInterface.IsActive), AccountInterface.GetEmail)))
}

// Deactivate reports whether the account existed, as the Python's
// try/except did.
func Deactivate(repo AccountRepository, accountId string) (success bool) {
	defer func() {
		if r := recover(); r != nil {
			if _, ok := r.(AccountNotFoundError); ok {
				success = false
				return
			}
			panic(r)
		}
	}()
	repo.Get(accountId).SetActive(false)
	return true
}

// The port's utils package, in the same file here so that the example
// compiles as one program.

func Map[T, U any](xs []T, f func(T) U) []U {
	out := make([]U, 0, len(xs))
	for _, x := range xs {
		out = append(out, f(x))
	}
	return out
}

func Filter[T any](xs []T, keep func(T) bool) []T {
	var out []T
	for _, x := range xs {
		if keep(x) {
			out = append(out, x)
		}
	}
	return out
}

func Sum(xs []int) int {
	total := 0
	for _, x := range xs {
		total += x
	}
	return total
}

func main() {
	repo := NewInMemoryAccountRepository()
	for i := range 1000 {
		id := fmt.Sprintf("acct-%04d", i)
		email := fmt.Sprintf("user%04d@example.com", i)
		if i%2 == 0 {
			repo.Add(NewFreeAccount(id, email))
		} else {
			repo.Add(NewTeamAccount(id, email, 1+i%10))
		}
	}
	fmt.Println("deactivate acct-0001:", Deactivate(repo, "acct-0001"))
	fmt.Println("deactivate missing:  ", Deactivate(repo, "missing"))
	fmt.Println("revenue:", repo.MonthlyRevenueCents(), "active:", len(repo.ActiveEmails()))

	revenue := testing.Benchmark(func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			repo.MonthlyRevenueCents()
		}
	})
	miss := testing.Benchmark(func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			Deactivate(repo, "missing")
		}
	})
	fmt.Printf("MonthlyRevenueCents: %6.0f ns/op %3d allocs/op\n", float64(revenue.NsPerOp()), revenue.AllocsPerOp())
	fmt.Printf("Deactivate (miss):   %6.0f ns/op %3d allocs/op\n", float64(miss.NsPerOp()), miss.AllocsPerOp())
}
