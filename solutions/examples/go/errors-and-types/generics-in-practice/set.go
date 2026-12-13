package main

import (
	"fmt"
	"iter"
	"maps"
	"slices"
	"strings"
)

// Set is an unordered collection of distinct values. The zero Set is not
// usable; make one with NewSet.
type Set[T comparable] struct {
	m map[T]struct{}
}

func NewSet[T comparable](vs ...T) Set[T] {
	s := Set[T]{m: make(map[T]struct{}, len(vs))}
	for _, v := range vs {
		s.Add(v)
	}
	return s
}

func (s Set[T]) Add(v T)          { s.m[v] = struct{}{} }
func (s Set[T]) Has(v T) bool     { _, ok := s.m[v]; return ok }
func (s Set[T]) Len() int         { return len(s.m) }
func (s Set[T]) All() iter.Seq[T] { return maps.Keys(s.m) }

// MapSet applies f to every element: before Go 1.27 a function, because a
// method could not have type parameters of its own.
func MapSet[T, U comparable](s Set[T], f func(T) U) Set[U] {
	out := NewSet[U]()
	for v := range s.All() {
		out.Add(f(v))
	}
	return out
}

// Map is the same operation as a generic method, legal since Go 1.27.
func (s Set[T]) Map[U comparable](f func(T) U) Set[U] {
	out := NewSet[U]()
	for v := range s.All() {
		out.Add(f(v))
	}
	return out
}

func main() {
	regions := NewSet("eu-west-1", "eu-central-1", "us-east-1")
	prefixes := regions.Map(func(r string) string { return r[:2] })
	fmt.Println(prefixes.Len(), slices.Sorted(prefixes.All()))
	lengths := MapSet(regions, func(r string) int { return len(r) })
	fmt.Println(slices.Sorted(lengths.All()))
	fmt.Println(regions.Has("us-east-1"), strings.Join(slices.Sorted(regions.All()), ","))
}
