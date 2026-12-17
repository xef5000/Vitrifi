# Native architecture targets

A `.target.vitrifi` file can describe one feature in `python`, `typescript`,
`javascript`, `ruby`, `go`, `rust`, `c`, `cpp`, `csharp`, `kotlin` or `php`.
Use a separate target per feature; select several to check them together.
Native-only projects need no JDK. [Java targets](targets.md) retain their
class-based syntax, attributed compiler analysis and runtime requirements.
Selecting Java alongside native targets still requires the Java analyzer.

## Try it

From the repository root, run these commands against the [Python and
TypeScript example](../examples/polyglot):

```sh
cargo run -- lint --root examples/polyglot --target Checkout.target.vitrifi
cargo run -- conform --root examples/polyglot --json
cargo run -- inspect --root examples/polyglot --json
cargo run -- generate --root examples/polyglot --check
cargo run -- check --root examples/polyglot
```

`lint` validates the contract without source. `conform` compares it to source
without reading snapshots. `inspect` includes the graph, inputs and analysis
scope. `generate` discovers targets and writes feature-local views without
approving changes; `generate --check` compares the views without writing.
`check` requires both conformance and current views. With explicit native targets it checks selected views; use a whole-root check to detect obsolete views from removed features. For CI, repeat `--target`
with each required contract on `conform` so deletion cannot silently reduce scope.

```vitrifi
target feature Checkout {
  purpose "Preview an order without changing the order table";
  cover python "checkout.py";
  boundary Api python ["checkout.py"];
  boundary Storage python ["store.py"];
  resource Orders table "orders";
  operation preview(db: "?") -> "?" {
    bind python "checkout.py::preview";
    dependencies [Storage];
    effects [db.read Orders];
    forbid [db.write Orders];
  }
}
```

Change `SELECT id FROM orders` to `DELETE FROM orders` in `store.py` and
rerun `conform`. The report identifies a forbidden write through
`checkout.py::preview` → `store.py::load`. Regenerating cannot grant permission.

## Reading the result

- **Coverage** uses exact repository-relative files, without leading `./`.
  A binding is `path::symbol`; methods use dotted names such as `Cart.save`.
  See [host selectors and import rules](native-languages.md). Each covered file
  and each reachable source operation must match exactly one boundary. `*`
  stays in a directory; `**` spans directories. Calls within the operation's
  boundary are implicit; list other permitted boundaries in `dependencies`.
- **Inventory** is syntactic, not a compiler's exported API. It checks callable
  declarations, excluding Python underscore names, non-capitalized Go names,
  Rust functions without `pub `, C/C++ leading `static` and recognized private
  or protected declarations. Other helpers can count as entries, including
  non-exported JS functions. Calls to helpers still propagate effects.
- **Signatures** compare ordered parameter type spellings and the return type,
  ignoring whitespace, not parameter names. `"?"` means no annotation was
  extracted; it is not a wildcard. Omit Python `self`/`cls` and Rust receivers.
  The header parser handles simple declarations, not type inference, aliases,
  complex destructuring, defaults or arbitrary nested language syntax.
- **Effects** are upper bounds. The `table` field names the literal resource
  identity for SQL and legacy contracts. For other resources prefer explicit
  kinds: `resource Audit file "audit.log";`, `resource Prices url "https://prices.test";`,
  `resource Updates topic "updates";` or `resource Worker process "worker";`.
  An effect or policy must match the declared kind. The JSON `table` property
  still holds the literal identity for compatibility; `kind` distinguishes it. Native `read`/`write`
  are aliases for `db.read`/`db.write`. The [bounded catalog](effects.md)
  also recognizes `fs.read`, `fs.write`, `http.request`, `message.publish`
  and `process.spawn`. Missing or dynamic resources, including unreported
  process arguments, are gaps, never wildcards. Generated views use coarser
  action names and retain exact source labels in comments; conformance uses
  the original facts, not the generated view.
- **Scope** is the selected languages' repository inventory (including both
  JS/TS or C/C++ when either is selected). Calls use unique lexical candidates
  in the same file or resolved local imports, not runtime dispatch. The effect
  adapter matches call spellings and exact AST positions. Aliases, macros,
  dynamic exports, implicit execution and
  library behavior may be missed or misattributed. Not every language has an
  effect catalog. Unresolved recorded calls produce `incomplete`; a known
  violation produces `failed` even when other calls are unresolved.

`passed` means the modeled static obligations held. It does not prove purity
or business behavior. `no_effect_on_error` and `no_effect_on_rejection` remain
`runtime_required`. Native `verify` and `evidence` are unsupported; [trace](trace.md)
checks supplied observations separately, not as trusted verification evidence.
