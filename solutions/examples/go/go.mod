// The modules a `go` block in a lesson (and a file in solutions/examples/go/)
// may import, besides the standard library. scripts/check_code_blocks.py builds
// every block and example file natively in a module with this go.mod and go.sum
// (content/LANGUAGE_GUIDE.md, "Code blocks"). Exercises build against
// crates/builder/toolchain/go instead; keep the versions the same.
//
// Adding a module (the only step that needs the network), from this directory:
//   go get <module>@<version>
// `go get` adds it here and to go.sum; do not run `go mod tidy`, which would drop
// every requirement (no Go file in this directory imports them). Commit both files.
module examples

go 1.27

require (
	github.com/google/go-cmp v0.7.0
	golang.org/x/sync v0.25.0
)

require golang.org/x/time v0.16.0 // indirect
