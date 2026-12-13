package cache

import "bytes"

var titles = map[string][]byte{}

// remember keeps the first line of a fetched page (pages are about 2 MB).
func remember(url string, page []byte) {
	end := bytes.IndexByte(page, '\n')
	if end < 0 {
		end = len(page)
	}
	titles[url] = page[:end]
}
