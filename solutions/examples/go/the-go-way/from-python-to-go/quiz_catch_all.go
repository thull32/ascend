package main

import "fmt"

func setPlan(plans map[string]string, id, plan string) (err error) {
	defer func() {
		if recover() != nil {
			err = fmt.Errorf("account %s not found", id)
		}
	}()
	plans[id] = plan
	return nil
}

func main() {
	var plans map[string]string
	fmt.Println(setPlan(plans, "acct-1", "team"))
}
