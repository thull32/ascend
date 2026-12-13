package exercise

import (
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"
)

// ErrUnknownUnit is returned, wrapped, for a period other than s, m or h.
var ErrUnknownUnit = errors.New("unknown unit")

// Rule limits requests under a path prefix to Limit per Per.
type Rule struct {
	Prefix string
	Limit  int
	Per    time.Duration
}

// ParseRules parses one rule per line, "<prefix> <limit>/<unit>", with unit
// s, m or h, as in "/api 100/s". Blank lines and lines starting with # are
// skipped. On a bad line it returns no rules and an error naming the line.
func ParseRules(text string) ([]Rule, error) {
	var rules []Rule
	for i, line := range strings.Split(text, "\n") {
		line = strings.TrimSpace(line)
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		r, err := parseRule(line)
		if err != nil {
			return nil, fmt.Errorf("parse rules: line %d: %w", i+1, err)
		}
		rules = append(rules, r)
	}
	return rules, nil
}

func parseRule(line string) (Rule, error) {
	fields := strings.Fields(line)
	if len(fields) != 2 {
		return Rule{}, fmt.Errorf("want \"<prefix> <limit>/<unit>\", got %q", line)
	}
	limitText, unitText, ok := strings.Cut(fields[1], "/")
	if !ok {
		return Rule{}, fmt.Errorf("%q has no /", fields[1])
	}
	limit, err := parseLimit(limitText)
	if err != nil {
		return Rule{}, err
	}
	per, err := parseUnit(unitText)
	if err != nil {
		return Rule{}, err
	}
	return Rule{Prefix: fields[0], Limit: limit, Per: per}, nil
}

func parseLimit(s string) (int, error) {
	v, err := strconv.Atoi(s)
	if err != nil {
		return 0, fmt.Errorf("limit: %w", err)
	}
	if v < 1 {
		return 0, fmt.Errorf("limit %d is below 1", v)
	}
	return v, nil
}

func parseUnit(s string) (time.Duration, error) {
	switch s {
	case "s":
		return time.Second, nil
	case "m":
		return time.Minute, nil
	case "h":
		return time.Hour, nil
	}
	return 0, fmt.Errorf("%w %q", ErrUnknownUnit, s)
}
