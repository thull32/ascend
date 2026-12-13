// Package render is the lesson's worked example after two rounds of
// profiling: a strings.Builder sized up front, and floats formatted into a
// stack buffer instead of a new string each.
package render

import (
	"strconv"
	"strings"
)

// Sample is one measurement: a metric name, its labels already formatted
// (`method="GET",code="200"`), and a value.
type Sample struct {
	Name   string
	Labels string
	Value  float64
}

// Render returns samples as `name{labels} value` lines.
func Render(samples []Sample) string {
	var b strings.Builder
	b.Grow(len(samples) * 64) // a guess at a typical line; Builder still grows if it is wrong
	var num [32]byte          // room for any float64 FormatFloat writes
	for _, s := range samples {
		b.WriteString(s.Name)
		b.WriteByte('{')
		b.WriteString(s.Labels)
		b.WriteString("} ")
		b.Write(strconv.AppendFloat(num[:0], s.Value, 'g', -1, 64))
		b.WriteByte('\n')
	}
	return b.String()
}
