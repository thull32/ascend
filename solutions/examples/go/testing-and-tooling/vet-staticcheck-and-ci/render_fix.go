// aux: the input of the go fix -diff the lesson shows (the stringsbuilder and errorsastype modernisers)
// Package render is lesson 3's Render before its fix, and an errors.As call:
// two things Go 1.27's go fix rewrites.
package render

import (
	"errors"
	"io/fs"
	"strconv"
)

// Sample is one measurement.
type Sample struct {
	Name   string
	Labels string
	Value  float64
}

// Render returns samples as `name{labels} value` lines.
func Render(samples []Sample) string {
	out := ""
	for _, s := range samples {
		out += s.Name + "{" + s.Labels + "} " + strconv.FormatFloat(s.Value, 'g', -1, 64) + "\n"
	}
	return out
}

// MissingPath returns the path of a missing file, if err says so.
func MissingPath(err error) (string, bool) {
	var pe *fs.PathError
	if errors.As(err, &pe) {
		return pe.Path, true
	}
	return "", false
}
