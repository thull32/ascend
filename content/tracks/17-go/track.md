---
slug: go
title: Go, Idiomatically
description: Write Go the way the teams that run it in production write it, from zero values and small interfaces to goroutine lifetimes and a standard-library service, with every convention traced to its reason.
icon: terminal
elective: true
---
Go is easy to start and easy to write badly. The language is small enough to learn in a weekend, so a fluent Python engineer is productive in days, and what they produce is Python in Go's clothes: class hierarchies rebuilt from embedding, `panic` standing in for exceptions, interfaces declared before anything implements them, goroutines started with no plan for stopping them. It compiles and passes its tests. A Go reviewer reads it as a foreign accent.

This track teaches the accent. It assumes fluency in another language (the examples start from Python) and the mechanics in [Go essentials](/learn/senior-craft/languages-for-senior-engineers/go-essentials): the scheduler, channels, interfaces, escape analysis and the garbage collector. It does not teach syntax. Each lesson starts from the habit you bring, shows what it becomes in Go, and replaces it with the convention and the reason behind it. Go's conventions are unusually well written down (Effective Go, Go Code Review Comments, Google's style guide), so each lesson cites the rule where one exists, and says where teams still disagree.

The exercises use the real toolchain. Your file is compiled on the server, checked by `go vet` and staticcheck, and run against tests you can read. Some start from code with a bug to fix, such as a goroutine that never exits; others start from code that passes every test and ask you to make it idiomatic. The quizzes ask you to predict what a program prints and to review a change the way a maintainer would. The race detector, sockets and a real database do not fit in a browser exercise, so the track ends in a capstone you build on your own machine: a small production service on `net/http` and Postgres.
