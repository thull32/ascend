package exercise

import "github.com/google/go-cmp/cmp"

// Version is a parsed semantic version.
type Version struct {
	Major, Minor, Patch int
	Pre                 []string // prerelease identifiers; nil when there are none
}

// T is the part of *testing.T that CheckParseVersion uses. In a real test
// file this would be func TestParseVersion(t *testing.T); taking T lets the
// grader run it against broken parsers and read what it reports.
type T interface {
	Run(name string, f func(t T)) bool
	Errorf(format string, args ...any)
	Helper()
}

// CheckParseVersion tests a ParseVersion implementation.
func CheckParseVersion(t T, parse func(string) (Version, error)) {
	tests := []struct {
		name    string
		in      string
		want    Version
		wantErr bool
	}{
		{name: "plain", in: "1.2.3", want: Version{Major: 1, Minor: 2, Patch: 3}},
		{name: "zeros", in: "0.0.0", want: Version{}},
		{name: "two digits", in: "10.20.30", want: Version{Major: 10, Minor: 20, Patch: 30}},
		{name: "prerelease", in: "1.2.3-alpha", want: Version{Major: 1, Minor: 2, Patch: 3, Pre: []string{"alpha"}}},
		{name: "dotted prerelease", in: "1.0.0-rc.1", want: Version{Major: 1, Pre: []string{"rc", "1"}}},
		{name: "empty", in: "", wantErr: true},
		{name: "two parts", in: "1.2", wantErr: true},
		{name: "four parts", in: "1.2.3.4", wantErr: true},
		{name: "leading v", in: "v1.2.3", wantErr: true},
		{name: "leading zero", in: "01.2.3", wantErr: true},
		{name: "not a number", in: "1.x.3", wantErr: true},
		{name: "empty prerelease", in: "1.2.3-", wantErr: true},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t T) {
			got, err := parse(tc.in)
			if gotErr := err != nil; gotErr != tc.wantErr {
				t.Errorf("ParseVersion(%q) error = %v, want error: %t", tc.in, err, tc.wantErr)
				return
			}
			if diff := cmp.Diff(tc.want, got); diff != "" {
				t.Errorf("ParseVersion(%q) mismatch (-want +got):\n%s", tc.in, diff)
			}
		})
	}
}
