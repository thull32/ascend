package main

import (
	"fmt"
	"net/netip"
	"strings"
)

// Email is a trimmed, lowercased address with one @, a non-empty local part
// and a dotted domain. Outside this package, ParseEmail is the only way to
// get one that is not the zero Email, which IsZero reports.
type Email struct {
	addr string
}

// ParseEmail is the only check; everything that holds an Email can rely on it.
func ParseEmail(s string) (Email, error) {
	addr := strings.ToLower(strings.TrimSpace(s))
	local, domain, ok := strings.Cut(addr, "@")
	if !ok || local == "" || strings.Contains(domain, "@") ||
		!strings.Contains(domain, ".") || strings.HasPrefix(domain, ".") || strings.HasSuffix(domain, ".") {
		return Email{}, fmt.Errorf("not an email address: %q", s)
	}
	return Email{addr: addr}, nil
}

func (e Email) String() string { return e.addr }

// IsZero reports whether e is the zero Email, which holds no address.
func (e Email) IsZero() bool { return e.addr == "" }

// Domain cannot fail: parsing guaranteed exactly one @.
func (e Email) Domain() string {
	_, domain, _ := strings.Cut(e.addr, "@")
	return domain
}

func main() {
	e, err := ParseEmail("  Ada@Example.com ")
	fmt.Println(e, e.Domain(), err)
	_, err = ParseEmail("ada@example")
	fmt.Println(err)

	var zero Email
	fmt.Printf("%q %v\n", zero, zero.IsZero())

	var ip netip.Addr // the standard library's model: a zero value that says so
	fmt.Println(ip.IsValid(), ip)
	ip, err = netip.ParseAddr("10.0.0.300")
	fmt.Println(ip.IsValid(), err)
}
