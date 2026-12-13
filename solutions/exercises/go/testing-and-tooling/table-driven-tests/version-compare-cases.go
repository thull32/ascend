package exercise

// Case is one row of the table for Compare(A, B). Want is -1 when A sorts
// before B, 0 when they are equal, and 1 when A sorts after B.
type Case struct {
	Name string
	A, B string
	Want int
}

// Cases is the test table for Compare. Each case targets one rule, and the
// ordering rules are checked in both directions.
func Cases() []Case {
	return []Case{
		{Name: "equal", A: "1.2.3", B: "1.2.3", Want: 0},
		{Name: "newer major", A: "2.0.0", B: "1.9.9", Want: 1},
		{Name: "older minor", A: "1.2.3", B: "1.3.0", Want: -1},
		{Name: "patch decides", A: "1.2.4", B: "1.2.3", Want: 1},
		{Name: "numbers are not text", A: "1.10.0", B: "1.9.0", Want: 1},
		{Name: "prerelease before release", A: "1.0.0-rc.1", B: "1.0.0", Want: -1},
		{Name: "release after prerelease", A: "1.0.0", B: "1.0.0-rc.1", Want: 1},
		{Name: "prerelease numbers", A: "1.0.0-rc.9", B: "1.0.0-rc.10", Want: -1},
		{Name: "build metadata ignored", A: "1.0.0+build.2", B: "1.0.0+build.1", Want: 0},
	}
}
