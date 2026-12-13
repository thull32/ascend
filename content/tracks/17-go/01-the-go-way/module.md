---
slug: the-go-way
title: The Go way
description: Write Go that reads like Go, with useful zero values, small interfaces declared by the code that uses them, composition instead of hierarchies, and packages named for what they provide.
---
Go's designers left things out on purpose: no inheritance, no exceptions, no default arguments, no operator overloading, and for a decade no generics. A Python engineer feels each absence in the first week and reaches for a substitute: a class hierarchy rebuilt from embedding, getters and setters on every field, an interface for every type "for testing", a `utils` package, a clever one-liner where three plain lines would do. All of it compiles. To a Go reviewer it reads as someone fighting the language.

This module is about not fighting it. It starts from that transliterated code and names the stance that replaces it: explicit over clever, plain over abstract, formatted by `gofmt` so that style is never a discussion. Then the building blocks as Go uses them. Zero values that are ready to use, and what slices and maps really are (so that aliasing, `append` and nil-versus-empty stop being surprises). Methods and interfaces: value and pointer receivers, method sets, implicit satisfaction, and the rule that interfaces are small and belong to the consumer, with the nil-interface trap along the way. Composition: embedding, constructors, functional options, and why exported fields are often fine. And packages: how to name them, what `internal/` is for, how project layout advice differs from project layout folklore, and how to stay out of import cycles.

Go's conventions are written down more thoroughly than almost any language's, in Effective Go, Go Code Review Comments and Google's style guide, so each lesson cites the rule and its reason. The exercises start from Python-shaped Go that passes its tests and ask you to make it Go, with `go vet` and staticcheck as the judges.
