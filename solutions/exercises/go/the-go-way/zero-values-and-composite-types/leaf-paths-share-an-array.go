package exercise

import "slices"

// A Category is a node in a product taxonomy.
type Category struct {
	Name     string
	Children []*Category
}

// LeafPaths returns the path from root to every leaf category, in
// depth-first order. For Electronics > Computers > Laptops the path is
// ["Electronics", "Computers", "Laptops"]. A nil root has no paths.
func LeafPaths(root *Category) [][]string {
	var paths [][]string
	var walk func(c *Category, path []string)
	walk = func(c *Category, path []string) {
		path = append(path, c.Name)
		if len(c.Children) == 0 {
			// path's backing array is shared with the siblings still to
			// be walked: store a copy that nobody else can write to.
			paths = append(paths, slices.Clone(path))
			return
		}
		for _, child := range c.Children {
			walk(child, path)
		}
	}
	if root != nil {
		walk(root, nil)
	}
	return paths
}
