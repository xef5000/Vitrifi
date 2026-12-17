# Find a file's contract and inspect evidence

Run from the repository root after `cargo build`:

```sh
target/debug/vitrifi map --root examples/checkout
target/debug/vitrifi contract domain/discounts.py --root examples/checkout
target/debug/vitrifi vet --root examples/workflow-checkout
target/debug/vitrifi assurance --root examples/checkout --json
```

These are read-only views. They do **not** invoke a JDK, run application code, execute declared checks, change generated files, or run full `workflow proof-check`. A scoped certificate and receipt can trigger read-only replay of abstract laws against Git endpoints. Add `--json` to any command to get the same `vitrifi.workspace/v1` snapshot used by the workbench. `contract` narrows the snapshot to one discovered repository file. Paths are relative to `--root` or absolute inside it. Ignored, missing, symlinked and outside files are not valid entries.

- `map` lists authored modules, targets and workflows, including operations, resources, boundaries, requirements, dependencies, bindings and decision records. Generated Java and native views appear separately under `generated`; they are not independent contracts. In trees with generated views, authored import closures are compiled separately, so cross-closure conflicts may be missed.
- `contract FILE` shows owning declarations and related edges and decisions. Selecting a specification includes imports and diagnostics from its owned source files. Targets and workflows with the same feature name remain separate contracts. Accepted decisions show their context as `why:`. Ownership means a declared binding, boundary, target cover or workflow class, **not** a person. Java class ownership uses syntax and package names, not resolved runtime wiring. Multiple contracts can apply to one file. An unclaimed file has an empty feature list and an explicit unknown, not permission to change it.
- `vet` summarizes compiler, lint and decision diagnostics, recorded check failures, review risks and unknowns. A declared write is a capability to review, not an observed write. Unowned supported sources can include tests or tooling. Vet is not a replacement for `conform`, `workflow check`, verification or a spec gate.
- `assurance` distinguishes static checks from scenario evidence and proof. Authored features are compiled; targets and workflows are linted without running conformance. The [claim ladder](assurance.md) checks existing records and their input identities. Use `verify` explicitly in a trusted checkout to produce fresh check records. Java dependencies outside the project withhold promotion; use `evidence --java` with the intended target selection to check external inputs.

## Reading JSON

`entry` is the selected path or null. `features` are sorted by `path`, with `kind`, `name`, `purpose`, `operations`, `resources`, `boundaries`, `requirements`, `checks`, `types` and language-specific fields. `ownership` rows link `path` to `feature` and `contract` via `via`. `edges` identify `from`, `relation`, `to`, `provenance` and `location`. `decisions`, `generated`, `diagnostics`, `risks`, `unknowns` and `limitations` provide context. `evidence` summarizes records without exposing command lines or captured output. `assurance` contains per-contract static, runtime, policy and proof statuses.

Target `coverage` rows identify both `language` and `unit`. For example, `{"language":"python","unit":"shop/cart.py"}` refers to that exact path, not a Java class. Target operations report the binding language. Each target resource has a `kind` and a literal identity in `table`. For backward compatibility, `covers` remains the untyped list of units. See `ladder` for per-claim evidence and its limits rather than treating a feature summary as proof.

`claims` contains one row per authored requirement. For example, after verification:

```json
{"id":"Cart::Persist","feature":"Cart","path":"cart.vitrifi","location":{"path":"cart.vitrifi","line":3,"column":3},"text":"Persist the cart","status":"passed","checks":[{"id":"Cart::Save","status":"passed"}]}
```

Only compiled `covers` edges count. Each fully qualified check ID must match a unique result in `.vitrifi/evidence.json`. A current failure or timeout makes the claim `failed`; results for a changed workspace are `stale`. An uncovered requirement, absent result, or unusable record leaves the claim `missing` unless another check failed or was stale. `passed` means **all** linked checks passed, not that the requirement is proved. Records are unsigned; the fingerprint excludes ignored files, external systems and toolchains.

`status` is `failed` for diagnostics or current matching failures (exit 1), `incomplete` for remaining unknowns (exit 0), otherwise `passed` (exit 0). Invalid arguments and read errors exit 2. Automation requiring complete evidence must inspect statuses, not just the exit code.
