# Rust call resolution

A Rust target covers source files, not a Cargo package. Bind a public function as
`src/lib.rs::submit` or an impl method as `src/store.rs::Writer.flush`.

```rust
// src/lib.rs
mod store;
use crate::store::{self as records, Writer as Sink};
pub fn submit(writer: &Sink) {
    records::validate();
    writer.flush();
}
```

The adapter follows declared modules (inline, `store.rs` or `store/mod.rs`),
`crate::`, `self::`, repeated `super::`, and module-level `use` paths including
nested groups and aliases. It considers `Type::method`, `Self::method`,
`self.method` and simple explicitly typed parameters. Resolved calls propagate
source-derived effects and reachable unknowns, not target permissions.

Missing or competing module files, ambiguous bindings, unrecognized receivers
and unmodeled external calls are analysis gaps. There is no fallback search for
same-named functions in unrelated modules. For calls from another module file,
`crate` requires a unique nearest `lib.rs` or `main.rs`.

This is lexical analysis, not rustc. It does not evaluate Cargo metadata, `cfg`,
custom module paths, macros, visibility, glob imports, re-export chains or
block-local scopes. Local shadowing and trait dispatch can invalidate a lexical
candidate. Generic inference, deref coercion and inferred receiver types are
outside its scope. A resolved edge is not proof of runtime dispatch or purity.
