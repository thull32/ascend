// aux: counts the lines and exported names of port.go and idiom.go; the lesson shows its numbers
// Command count reports, for each Go file named on the command line, its lines
// of code (not blank, not comment-only) outside func main, and every exported
// name a caller of the package could use: types, functions, variables,
// methods, struct fields and interface methods.
//
//	go run count.go port.go idiom.go
package main

import (
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"strings"
)

func main() {
	for _, path := range os.Args[1:] {
		fset := token.NewFileSet()
		f, err := parser.ParseFile(fset, path, nil, parser.ParseComments)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		src, err := os.ReadFile(path)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		var names []string
		mainStart, mainEnd := 0, 0
		for _, d := range f.Decls {
			switch d := d.(type) {
			case *ast.FuncDecl:
				if d.Name.Name == "main" {
					mainStart, mainEnd = fset.Position(d.Pos()).Line, fset.Position(d.End()).Line
				}
				if d.Name.IsExported() {
					names = append(names, d.Name.Name)
				}
			case *ast.GenDecl:
				for _, s := range d.Specs {
					switch s := s.(type) {
					case *ast.TypeSpec:
						if !s.Name.IsExported() {
							continue
						}
						names = append(names, s.Name.Name)
						switch t := s.Type.(type) {
						case *ast.StructType:
							for _, fl := range t.Fields.List {
								for _, n := range fl.Names {
									if n.IsExported() {
										names = append(names, s.Name.Name+"."+n.Name)
									}
								}
							}
						case *ast.InterfaceType:
							for _, m := range t.Methods.List {
								for _, n := range m.Names {
									names = append(names, s.Name.Name+"."+n.Name)
								}
							}
						}
					case *ast.ValueSpec:
						for _, n := range s.Names {
							if n.IsExported() {
								names = append(names, n.Name)
							}
						}
					}
				}
			}
		}
		code := 0
		for i, line := range strings.Split(string(src), "\n") {
			n := i + 1
			t := strings.TrimSpace(line)
			if t == "" || strings.HasPrefix(t, "//") || (n >= mainStart && n <= mainEnd) {
				continue
			}
			code++
		}
		fmt.Printf("%s: %d lines of code outside main, %d exported names\n", path, code, len(names))
		fmt.Printf("  %s\n", strings.Join(names, " "))
	}
}
