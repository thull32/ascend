// Command quiz_patch applies a partial update decoded into a plain struct.
package main

import (
	"encoding/json"
	"fmt"
)

type User struct {
	Name string `json:"name"`
	Age  int    `json:"age"`
}

func main() {
	u := User{Name: "Ada", Age: 36}
	var patch User
	json.Unmarshal([]byte(`{"age": 37}`), &patch)
	u.Name, u.Age = patch.Name, patch.Age
	fmt.Printf("%+v\n", u)
}
