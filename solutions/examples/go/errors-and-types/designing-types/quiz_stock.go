package inventory

// Stock is what the inventory API returns for one product. A quantity of 0
// means sold out, and clients show "sold out" when they see it.
type Stock struct {
	SKU      string `json:"sku"`
	Quantity int    `json:"quantity,omitempty"`
}
