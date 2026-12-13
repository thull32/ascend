// utils has helpers that are used all over the service.
package utils

import (
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
)

const DEFAULT_CURRENCY = "EUR"

// formats an amount of money for display
type UtilsMoneyFormatter struct {
	Currency string
}

func (self UtilsMoneyFormatter) FormatMoney(cents int64) string {
	return fmt.Sprintf("%s %d.%02d", self.Currency, cents/100, cents%100)
}

func GetEnvOrDefault(key string, default_value string) string {
	if v, ok := os.LookupEnv(key); ok {
		return v
	}
	return default_value
}

func ParseUserId(raw string) (int, error) {
	id, err := strconv.Atoi(strings.TrimSpace(raw))
	if err != nil || id <= 0 {
		return 0, errors.New("Invalid user id.")
	}
	return id, nil
}
