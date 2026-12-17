# Go source calls

Go architecture targets use repository-relative file coverage and symbols such
as `api/cart.go::Show` or `storage/api.go::Store.Read`. The adapter reads source
without invoking Go. Only a unique source candidate propagates its effects and
unresolved calls to callers.

For example, given `module example.com/cart` in the root `go.mod`:

```go
package api

import db "example.com/cart/storage"

func Show(s *db.Store) {
    prepare()
    s.Read()
    db.Flush()
}
```

`prepare` is looked up in package `api` in the caller's directory. `s.Read`
looks for `Store.Read` and `db.Flush` for `Flush` in `storage/`, irrespective
of filenames. Grouped imports are supported. Without an explicit alias, the
imported package's declared name is used, not the final directory component.
Without `go.mod`, imports must match repository-relative directories exactly.
Production callers and imported packages exclude `_test.go` files.

Receiver evidence includes named method receivers, concrete parameters,
explicitly typed local variables and simple bindings such as `s := &db.Store{}`.
Interface dispatch, function values, promoted methods, factory return types,
complex selectors and conflicting bindings are not inferred. Multiple candidates
(e.g. platform-specific definitions) remain unknown. This is lexical evidence,
not Go type checking or scope analysis: repeated names within a function can
prevent a match. Dot and blank imports do not supply qualified bindings. No
workspace, nested module, replacement, vendor or build-tag selection is run.
The [native language inventory](native-languages.md) describes import edges,
which are package-wide and separate from resolved operation calls.
