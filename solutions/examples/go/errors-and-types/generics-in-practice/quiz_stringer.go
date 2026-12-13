package audit

import (
	"fmt"
	"log"
)

// Record logs any value that can describe itself.
func Record[T fmt.Stringer](v T) {
	log.Println("audit:", v.String())
}
