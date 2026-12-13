package netcfg

import "fmt"

// Port is a TCP port number between 1 and 65535.
type Port struct {
	Number int
}

// NewPort returns the port, or an error if n is out of range.
func NewPort(n int) (Port, error) {
	if n < 1 || n > 65535 {
		return Port{}, fmt.Errorf("port %d out of range", n)
	}
	return Port{Number: n}, nil
}
