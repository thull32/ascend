// Command is_as shows what == and a type assertion see once an error is
// wrapped, and what errors.Is, errors.As and errors.AsType see.
package main

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
)

func loadConfig(path string) error {
	f, err := os.Open(path)
	if err != nil {
		return fmt.Errorf("load config: %w", err)
	}
	return f.Close()
}

func main() {
	err := loadConfig("/etc/ascend/missing.toml")
	fmt.Println(err)

	_, isPathErr := err.(*fs.PathError)
	fmt.Println("err == fs.ErrNotExist:      ", err == fs.ErrNotExist)
	fmt.Println("err.(*fs.PathError) ok:     ", isPathErr)
	fmt.Println("errors.Is(err, ErrNotExist):", errors.Is(err, fs.ErrNotExist))

	var pe *fs.PathError
	if errors.As(err, &pe) {
		fmt.Println("errors.As:     op", pe.Op, "path", pe.Path)
	}
	if pe, ok := errors.AsType[*fs.PathError](err); ok {
		fmt.Println("errors.AsType: op", pe.Op, "path", pe.Path)
	}

	for e := err; e != nil; e = errors.Unwrap(e) {
		fmt.Printf("%-18T == ErrNotExist: %-5v  %q\n", e, e == fs.ErrNotExist, e.Error())
	}
}
