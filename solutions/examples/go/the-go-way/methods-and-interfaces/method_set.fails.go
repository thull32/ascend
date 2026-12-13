package main

type Window struct {
	Limit int
	used  int
}

func (w *Window) Allow() bool {
	if w.used >= w.Limit {
		return false
	}
	w.used++
	return true
}

type Allower interface{ Allow() bool }

func main() {
	var w Window
	w.Allow() // fine: w is addressable, so this is (&w).Allow()

	var a Allower = Window{Limit: 2}
	windows := map[string]Window{"ana": {Limit: 2}}
	windows["ana"].Allow()
	_ = a
}
