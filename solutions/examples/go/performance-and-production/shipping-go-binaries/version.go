// Command version serves its own build information at /version: the module
// version, the commit and the toolchain that the go command stamped into it.
package main

import (
	"encoding/json"
	"log"
	"net/http"
	"runtime"
	"runtime/debug"
)

// versionHandler reads the build information once, at start-up: it cannot
// change while the process runs.
func versionHandler() http.Handler {
	body := map[string]string{"go": runtime.Version()}
	if info, ok := debug.ReadBuildInfo(); ok {
		body["version"] = info.Main.Version // "v0.3.1", a pseudo-version, or "(devel)"
		for _, s := range info.Settings {
			switch s.Key {
			case "vcs.revision", "vcs.time", "vcs.modified":
				body[s.Key] = s.Value
			}
		}
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		json.NewEncoder(w).Encode(body)
	})
}

func main() {
	mux := http.NewServeMux()
	mux.Handle("GET /version", versionHandler())
	log.Fatal(http.ListenAndServe("127.0.0.1:47080", mux))
}
