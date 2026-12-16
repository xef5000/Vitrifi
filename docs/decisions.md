# Feature-local architecture decisions

Keep the reasoning for a choice next to the affected feature. For example, with
`checkout/cart.py` in the repository, put this JSON object in
`checkout/preview.decision.vitrifi`:

```json
{
  "id": "ADR-17",
  "title": "Keep previews read-only",
  "status": "accepted",
  "context": "Customers retry previews and should not reserve inventory.",
  "decision": "Read the cart and calculate the price without reserving stock.",
  "consequences": "Checkout must revalidate price and availability.",
  "feature": "Checkout",
  "paths": ["cart.py"],
  "symbols": ["Cart.preview"],
  "alternatives": ["Reserve stock until the preview expires"],
  "supersedes": []
}
```

```sh
vitrifi decisions --root .                       # lint and list the whole repository
vitrifi decisions ADR-17 --root . --json         # why this choice was made
vitrifi decisions checkout/cart.py --root .      # choices linked to this file
vitrifi decisions Cart.preview --root .          # exact symbol label
vitrifi decisions Checkout --root .              # exact feature label
```

Each file contains one record. The first six fields above are required and
nonblank. `why` is accepted instead of `context`. Use a unique, case-sensitive
ID starting with an ASCII letter or digit and continuing with letters, digits,
`.`, `_` or `-`. Unknown fields and duplicate or blank list entries are errors.

- Status is `proposed`, `accepted`, `rejected`, `deprecated` or `superseded`.
  When replacing a decision, mark the old record `superseded` and put its ID
  in the new record's `supersedes` list. Each superseded ID must have exactly
  one replacement. Missing references, cycles and replacements by proposed or
  rejected decisions fail validation.
- `paths` names existing repository files relative to the record, not globs.
  Use `/` separators. Discovery follows the compiler's ignore and symlink
  rules. Update paths on moves or remove stale links, even on older records.
- `feature` and `symbols` are authored labels, not checked language bindings.
  Decisions explain intent; they do not enforce a policy, establish that code
  implements it, execute checks or provide verification evidence.

Queries validate **all** discovered records before filtering. An exact ID wins;
otherwise a query matches a feature, symbol, linked file or decision file.
File queries and output paths are relative to `--root`. A missing query result
or invalid repository exits nonzero. With no query an empty list is valid.
Successful JSON contains `status: "passed"` and a `decisions` array sorted by
ID, including each record's source `path`. Ordinary `lint` and `check` also
validate the records before evaluating their own contracts.

`why FILE` is shorthand for `decisions FILE`. An accepted record with an
explicit `paths` link to a diagnostic's file adds `why` to the diagnostic in
JSON. This provides file-level context, not a claim that the decision caused
that exact failure. See [checkout](../examples/polyglot/Checkout.decision.vitrifi)
for a record linked to both an authored target and its Python implementation.
