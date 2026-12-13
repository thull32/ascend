// aux: the run-time panic the lesson shows when an embedded "abstract" method is not overridden
// Command forgotten_override shows the port's "abstract method" failing at
// run time: a new subclass that forgets to override compiles cleanly.
package main

import "fmt"

type BaseAccount struct {
	accountId string
	active    bool
}

func (this *BaseAccount) IsActive() bool { return this.active }

// MonthlyFeeCents is "abstract": every subclass must override it.
func (this *BaseAccount) MonthlyFeeCents() int { panic("not implemented") }

type TeamAccount struct {
	BaseAccount
	seats int
}

func (this *TeamAccount) MonthlyFeeCents() int { return 1200 * this.seats }

// EnterpriseAccount was added a year later. Nobody overrode MonthlyFeeCents.
type EnterpriseAccount struct {
	BaseAccount
	contractId string
}

type AccountInterface interface {
	IsActive() bool
	MonthlyFeeCents() int
}

func main() {
	accounts := []AccountInterface{
		&TeamAccount{BaseAccount{"acct-1", true}, 3},
		&EnterpriseAccount{BaseAccount{"acct-2", true}, "C-1001"},
	}
	total := 0
	for _, a := range accounts {
		total += a.MonthlyFeeCents()
	}
	fmt.Println(total)
}
