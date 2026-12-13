// Package jsonshim holds the marshal method of encoding/json's encodeState,
// copied verbatim from Go 1.27.1's src/encoding/json/encode.go (lines 332 to
// 344), with stand-ins for the types it uses so that it compiles on its own.
package jsonshim

import "reflect"

// jsonError is an error wrapper type for internal use only, as in encode.go.
type jsonError struct{ error }

type encOpts struct{}

type encodeState struct{}

func (e *encodeState) reflectValue(v reflect.Value, opts encOpts) {}

func (e *encodeState) marshal(v any, opts encOpts) (err error) {
	defer func() {
		if r := recover(); r != nil {
			if je, ok := r.(jsonError); ok {
				err = je.error
			} else {
				panic(r)
			}
		}
	}()
	e.reflectValue(reflect.ValueOf(v), opts)
	return nil
}
