package exercise

import (
	"runtime"
	"runtime/debug"
)

// Build describes the running binary: the /version endpoint returns it and
// the service logs it once at start-up.
type Build struct {
	Version  string // the main module's version: "v1.4.2", a pseudo-version, or "devel"
	Revision string // the full VCS commit hash, or "unknown"
	Time     string // the commit time as stamped (RFC 3339), or ""
	Modified bool   // built from a working tree with uncommitted changes
	Go       string // the toolchain that built it, such as "go1.27.5"
}

// FromBuildInfo turns what debug.ReadBuildInfo returned into a Build.
// It never fails: a binary without build information is still a binary.
func FromBuildInfo(info *debug.BuildInfo, ok bool) Build {
	b := Build{Version: "devel", Revision: "unknown", Go: runtime.Version()}
	if !ok || info == nil {
		return b
	}
	if v := info.Main.Version; v != "" && v != "(devel)" {
		b.Version = v
	}
	if info.GoVersion != "" {
		b.Go = info.GoVersion
	}
	for _, s := range info.Settings {
		switch s.Key {
		case "vcs.revision":
			b.Revision = s.Value
		case "vcs.time":
			b.Time = s.Value
		case "vcs.modified":
			b.Modified = s.Value == "true"
		}
	}
	return b
}

// Current describes the running binary.
func Current() Build {
	return FromBuildInfo(debug.ReadBuildInfo())
}

// String formats a Build for a log line: "v1.4.2 (3f2a9c1d0e4b, modified) go1.27.5",
// with the revision shortened to at most 12 characters.
func (b Build) String() string {
	rev := b.Revision
	if len(rev) > 12 {
		rev = rev[:12]
	}
	s := b.Version + " (" + rev
	if b.Modified {
		s += ", modified"
	}
	return s + ") " + b.Go
}
