// Command tags validates the same bad input as api.go with
// go-playground/validator's struct tags and prints what the library reports.
package main

import (
	"errors"
	"fmt"

	"github.com/go-playground/validator/v10"
)

type CreateUser struct {
	Name  string `json:"name" validate:"required,max=100"`
	Email string `json:"email" validate:"required,email"`
	Age   int    `json:"age" validate:"gte=13,lte=150"`
}

// One validator for the process: it caches what it learns about each type.
var validate = validator.New(validator.WithRequiredStructEnabled())

func main() {
	err := validate.Struct(CreateUser{Name: "", Email: "ada at example", Age: 7})
	fmt.Println(err)
	var fields validator.ValidationErrors
	if errors.As(err, &fields) {
		for _, f := range fields {
			fmt.Printf("field=%s tag=%s param=%q\n", f.Field(), f.Tag(), f.Param())
		}
	}
}
