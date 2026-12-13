// Package exercise names every blessed module, so `go mod tidy` keeps them
// in go.mod and go.sum, and warms the build cache with the standard library
// packages exercises commonly use. Jobs replace this file with the learner's
// exercise.go; they copy only go.mod and go.sum.
package exercise

import (
	_ "bufio"
	_ "bytes"
	_ "cmp"
	_ "container/heap"
	_ "container/list"
	_ "context"
	_ "encoding/json"
	_ "errors"
	_ "fmt"
	_ "io"
	_ "iter"
	_ "maps"
	_ "math"
	_ "math/rand/v2"
	_ "net/http"
	_ "net/http/httptest"
	_ "regexp"
	_ "slices"
	_ "sort"
	_ "strconv"
	_ "strings"
	_ "sync"
	_ "sync/atomic"
	_ "time"
	_ "unicode"
	_ "unicode/utf8"

	_ "github.com/google/go-cmp/cmp"
	_ "github.com/google/go-cmp/cmp/cmpopts"
	_ "golang.org/x/sync/errgroup"
	_ "golang.org/x/sync/semaphore"
	_ "golang.org/x/sync/singleflight"
)
