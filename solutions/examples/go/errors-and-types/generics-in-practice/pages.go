package main

import (
	"errors"
	"fmt"
	"iter"
	"slices"
)

// Page is one page of a paginated API listing.
type Page struct {
	Items []string
	Next  string // the next page's cursor; "" on the last page
}

// Items yields every item of every page. It fetches a page only when the loop
// asks for that page's first item, and stops fetching as soon as the loop
// stops. A failed fetch is yielded once, as the error, and ends the sequence.
func Items(fetch func(cursor string) (Page, error)) iter.Seq2[string, error] {
	return func(yield func(string, error) bool) {
		cursor := ""
		for {
			page, err := fetch(cursor)
			if err != nil {
				yield("", err)
				return
			}
			for _, item := range page.Items {
				if !yield(item, nil) {
					return
				}
			}
			if page.Next == "" {
				return
			}
			cursor = page.Next
		}
	}
}

// fakeAPI serves three pages, and fails on a fourth fetch if asked.
func fakeAPI(fetches *int) func(string) (Page, error) {
	pages := map[string]Page{
		"":   {Items: []string{"inv-1", "inv-2"}, Next: "p2"},
		"p2": {Items: []string{"inv-3", "inv-4"}, Next: "p3"},
		"p3": {Items: []string{"inv-5"}, Next: "p4"},
	}
	return func(cursor string) (Page, error) {
		*fetches++
		p, ok := pages[cursor]
		if !ok {
			return Page{}, errors.New("503 from the invoices API")
		}
		return p, nil
	}
}

func main() {
	var fetches int
	for item, err := range Items(fakeAPI(&fetches)) {
		if err != nil {
			fmt.Println("error:", err)
			break
		}
		if item == "inv-3" {
			fmt.Println("found", item)
			break
		}
	}
	fmt.Println("fetches:", fetches)

	fetches = 0
	var all []string
	for item, err := range Items(fakeAPI(&fetches)) {
		if err != nil {
			fmt.Println("error after", len(all), "items:", err)
			break
		}
		all = append(all, item)
	}
	fmt.Println("fetches:", fetches)

	evens := slices.Collect(Evens(5))
	fmt.Println(evens)
}

// Evens yields 0, 2, 4, ... : n values.
func Evens(n int) iter.Seq[int] {
	return func(yield func(int) bool) {
		for i := range n {
			if !yield(2 * i) {
				return
			}
		}
	}
}
