package main

import "fmt"

// Method is how an order was paid: a Card, a BankTransfer or a Voucher.
// The unexported method seals the interface: no other package can add a
// variant, because no other package can implement isMethod.
type Method interface {
	isMethod()
}

type Card struct{ Last4 string }

type BankTransfer struct{ IBAN string }

type Voucher struct {
	Code  string
	Cents int64
}

func (Card) isMethod()         {}
func (BankTransfer) isMethod() {}
func (Voucher) isMethod()      {}

// Describe names the payment method for a receipt.
func Describe(m Method) (string, error) {
	switch m := m.(type) {
	case Card:
		return "card ending " + m.Last4, nil
	case BankTransfer:
		return "transfer from " + m.IBAN[:4] + "…", nil
	case Voucher:
		return fmt.Sprintf("voucher %s (%d.%02d)", m.Code, m.Cents/100, m.Cents%100), nil
	default:
		return "", fmt.Errorf("unexpected payment method %T", m)
	}
}

func main() {
	for _, m := range []Method{Card{"4242"}, Voucher{"WELCOME", 500}, nil, &Card{"1881"}} {
		s, err := Describe(m)
		if err != nil {
			fmt.Println("error:", err)
			continue
		}
		fmt.Println(s)
	}
}
