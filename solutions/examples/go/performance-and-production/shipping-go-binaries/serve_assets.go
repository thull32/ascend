// Command serve_assets serves a directory of static files from an fs.FS.
//
// In the lesson's service, staticFiles is declared with //go:embed static as an
// embed.FS. An embed directive needs the files on disk beside the source, so
// this standalone copy uses an in-memory fs.FS with the same contents; the
// serving code is identical, because both are an fs.FS.
package main

import (
	"io/fs"
	"log"
	"net/http"
	"testing/fstest"
)

var staticFiles fs.FS = fstest.MapFS{
	"static/index.html": {Data: []byte("<!doctype html><title>shipdemo</title><h1>Hello from an embedded file</h1>\n")},
}

func routes() (http.Handler, error) {
	assets, err := fs.Sub(staticFiles, "static") // serve static/index.html as /index.html
	if err != nil {
		return nil, err
	}
	mux := http.NewServeMux()
	mux.Handle("GET /", http.FileServerFS(assets)) // Go 1.22
	return mux, nil
}

func main() {
	h, err := routes()
	if err != nil {
		log.Fatal(err)
	}
	log.Fatal(http.ListenAndServe("127.0.0.1:47080", h))
}
