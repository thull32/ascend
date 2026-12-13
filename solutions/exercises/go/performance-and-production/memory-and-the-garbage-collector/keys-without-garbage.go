package exercise

import "strconv"

// Keys returns the cache key "<tenant>/<id>" for each order ID, in order.
func Keys(tenant string, ids []int) []string {
	keys := make([]string, 0, len(ids))
	for _, id := range ids {
		buf := make([]byte, 0, 64) // does not escape: on the stack while it fits
		buf = append(buf, tenant...)
		buf = append(buf, '/')
		buf = strconv.AppendInt(buf, int64(id), 10)
		keys = append(keys, string(buf)) // the one allocation per key
	}
	return keys
}
