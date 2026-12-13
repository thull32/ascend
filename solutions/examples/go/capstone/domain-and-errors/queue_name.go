package main

import (
	"encoding/json"
	"fmt"
	"regexp"
)

var queueName = regexp.MustCompile(`^[a-z0-9][a-z0-9_-]{0,62}$`)

// QueueName is a valid queue name. Outside its package, ParseQueueName (and
// decoding, which calls it) is the only way to get one that is not the zero
// QueueName.
type QueueName struct {
	name string
}

// ParseQueueName is the one place where text becomes a QueueName.
func ParseQueueName(s string) (QueueName, error) {
	if !queueName.MatchString(s) {
		return QueueName{}, fmt.Errorf("%q is not a queue name", s)
	}
	return QueueName{name: s}, nil
}

func (q QueueName) String() string { return q.name }

// UnmarshalText makes decoding go through ParseQueueName.
func (q *QueueName) UnmarshalText(b []byte) error {
	parsed, err := ParseQueueName(string(b))
	if err != nil {
		return err
	}
	*q = parsed
	return nil
}

func main() {
	var req struct {
		Queue QueueName `json:"queue"`
	}
	for _, body := range []string{`{"queue":"emails"}`, `{"queue":"Emails"}`, `{}`} {
		req.Queue = QueueName{}
		err := json.Unmarshal([]byte(body), &req)
		fmt.Printf("%-20s %q %v\n", body, req.Queue, err)
	}
}
