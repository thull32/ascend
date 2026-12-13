package main

import (
	"fmt"
	"reflect"
	"strings"

	"github.com/google/go-cmp/cmp"
)

func main() {
	var want []string // the test's table leaves want unset: nil
	got := strings.Fields("   ")
	fmt.Println(reflect.DeepEqual(got, want), cmp.Equal(got, want))
}
