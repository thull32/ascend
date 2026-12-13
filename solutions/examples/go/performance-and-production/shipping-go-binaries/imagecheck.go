// aux: reports what a container base image gives a static Go binary; the lesson shows its output per image
// Command imagecheck reports what a container base image provides to a static
// Go binary: the time zone database, CA certificates, a user database and a shell.
package main

import (
	"context"
	"fmt"
	"net/http"
	"os"
	"os/user"
	"time"
)

func main() {
	if _, err := time.LoadLocation("Europe/London"); err != nil {
		fmt.Println("time zones:  ", err)
	} else {
		fmt.Println("time zones:   ok")
	}

	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	req, _ := http.NewRequestWithContext(ctx, http.MethodHead, "https://proxy.golang.org", nil)
	if resp, err := http.DefaultClient.Do(req); err != nil {
		fmt.Println("https:       ", err)
	} else {
		resp.Body.Close()
		fmt.Println("https:        ok")
	}

	if u, err := user.Current(); err != nil {
		fmt.Printf("user:         uid %d: %v\n", os.Getuid(), err)
	} else {
		fmt.Printf("user:         uid %s (%s)\n", u.Uid, u.Username)
	}

	if _, err := os.Stat("/bin/sh"); err != nil {
		fmt.Println("shell:        none")
	} else {
		fmt.Println("shell:        /bin/sh")
	}
}
