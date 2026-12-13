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

require (
	github.com/gabriel-vasile/mimetype v1.4.16 // indirect
	github.com/go-playground/locales v0.14.2 // indirect
	github.com/go-playground/universal-translator v0.18.2 // indirect
	github.com/go-playground/validator/v10 v10.30.6 // indirect
	github.com/jackc/pgpassfile v1.0.0 // indirect
	github.com/jackc/pgservicefile v0.0.0-20240606120523-5a60cdf6a761 // indirect
	github.com/jackc/pgx/v5 v5.13.0 // indirect
	github.com/jackc/puddle/v2 v2.2.3 // indirect
	github.com/leodido/go-urn v1.5.0 // indirect
	golang.org/x/crypto v0.58.0 // indirect
	golang.org/x/sys v0.49.0 // indirect
	golang.org/x/text v0.43.0 // indirect
)
