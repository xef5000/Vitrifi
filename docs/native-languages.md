# Native source analysis in 0.4

Vitrifi uses bundled Tree-sitter grammars. Feature compilation reads UTF-8 files
selected by a `bind` or a boundary glob. It does not run a compiler, interpreter,
package manager, build script or preprocessor. A syntax error produces
`HOST_SYNTAX`; the resulting facts may be partial.

```vitrifi
feature Checkout {
  boundary Api ["./api/*.go"] allows [Store];
  boundary Store ["./store/*.go"] allows [];
  operation save() -> Unit {
    bind go "./api/cart.go" symbol "Cart.Save";
    effects [];
  }
}
```

Here `Cart.Save` selects `func (c *Cart) Save()` in the named file. Binding checks
language and selector existence, **not** signature compatibility or implementation
behavior. Use dotted selectors for nested symbols, without the file's package
or C#/PHP namespace. Overloaded names have a `~` signature hash suffix and, for
identical signatures, an occurrence suffix. Calls are source spellings attached
to the enclosing declaration; they are not resolved call targets.

## Additional language keys

| Binding | Extensions | Typical selectors | Local import rule |
| --- | --- | --- | --- |
| `go` | `.go` | `Save`, `Cart.Save` | Individual or grouped imports, including aliases. The compiler strips the root `go.mod` module prefix, then matches the directory's non-test Go files. Without that manifest only exact repository-relative directories match. |
| `rust` | `.rs` | `save`, `Cart.save`, `api.save` | External `mod` and explicit `crate::`, `self::`, `super::` paths in `use` (including groups and aliases). Looks for `name.rs` or `name/mod.rs`, not both. `crate` needs an ancestor `lib.rs` or `main.rs`. |
| `c` | `.c`, `.h` | `save`, `Cart` | Quoted includes relative to the including file. |
| `cpp` | `.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx` | `api.Cart.save` | Same as C; either grammar can include a header from the other. `.h` always uses C. Function definitions, not prototypes, are binding targets. |
| `csharp` | `.cs` | `Cart.Save` | `using` resolves to a declared namespace's files or a unique top-level type, including simple aliases and static imports. |
| `kotlin` | `.kt`, `.kts` | `save`, `Cart.save` | Imports resolve to a declared top-level symbol or package wildcard, including aliases. |
| `php` | `.php` | `save`, `Cart.save` | Use `<?php` tags. Namespace `use` clauses match named declarations. Literal `include`/`require` and `_once` forms are treated as file-relative. |

Python, Ruby, JavaScript, TypeScript and Java remain available. The Rust API
`host::LANGUAGES` lists each key with its extensions (without dots),
`host::language_for` detects the language and `host::analyze` returns a `HostFile`.
`host::ImportResolver::new(&files)` indexes a supplied inventory; call
`set_go_module` with manifest text to enable module-prefix matching. Feature
compilation does this automatically and includes the manifest in its revision.

## What a boundary result means

Only resolved local import edges are checked. Package/namespace matching needs
parsed target declarations, so select both sides of the boundary. Path rules
can also find repository files outside the selected set. Package-wide edges can
include files whose symbols are never referenced. Unresolved imports are counted;
computed paths or unsupported syntax may produce no import fact at all.

There is no build-configuration or runtime resolution: for example Go workspaces,
replacements and build tags, Rust custom module paths, inline module layouts and
macros, C/C++ search paths and conditional compilation, C# project references,
Kotlin classpaths, multiple namespaces per file, and PHP autoloaders/include
paths are not modeled. Angle-bracket includes are recorded but not resolved.
A clean check is not evidence that all dependencies have been found.
