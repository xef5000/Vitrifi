# How strongly is a claim backed?

`vitrifi assurance` lists the strongest available evidence for each architectural promise, then the unproven obligations and next steps. `assurance --json`, `map --json` and `contract FILE --json` expose `ladder[]` in the workspace report. Match by **path and id**: a workflow and an independent target can share a feature and operation name. The existing `claims[]` requirement/check links, feature summaries and workspace exit status are unchanged. The ladder is not a CI pass/fail gate.

| Level | What supports it | What it does not say |
| --- | --- | --- |
| `declared` | An authored effect bound, policy, boundary, API scope, requirement, decision or workflow claim. | Not an observation. Decisions need human review. |
| `derived` | A successful `generate` recorded current source fingerprints, a matching root binding and the exact generated effect graph. | Not target agreement. A generated feature does not establish target policies, public API completeness or allowed dependencies. |
| `conformed` | Explicit `conform` passed on the selected targets and implementation. Operations match feature, binding and name. Policies require an exact passing static result. | Only modeled syntax, calls, resources and effects. Paths requiring runtime evidence remain `runtime_required`. |
| `executed` | All linked requirement checks passed for this workspace, or fresh target-linked Java verification recorded an instrumented invocation of the exact method and obligation. | Not every path. The synchronous Spring/JDBC adapter covers a SQL subset, not bypassed instrumentation or asynchronous work. |
| `proved` | A scoped check receipt and independent kernel replay establish abstract workflow equivalence to a specific immutable Git commit. | Never transferred to effect bounds, policies, Java action semantics or business correctness. |

`level` and `status` answer different questions. For example, a fresh static violation is `violated`, not positive support. A failed aggregate run leaves unrelated claims `unknown` unless they have their own explicit result. Even a passing scoped policy result in a failed run does not earn `conformed`. Rows include `subject`, `kind`, `provenance`, `limits`, evidence paths, hashes, freshness and reasons, and a suggested `next` action. Not every kind can reach every level.

## Producing evidence

```sh
vitrifi generate
vitrifi conform --target Shop.target.vitrifi
vitrifi assurance --json
# Only in a trusted project, when the target has Java instrumentation:
vitrifi verify --target Shop.target.vitrifi -- mvn test
```

`generate` writes `.vitrifi/derived-views.json` after successful generation, not on `--check`. A marker alone is insufficient, even when a source edit leaves the rendered graph unchanged. Explicit completed `conform` runs replace `.vitrifi/conformance.json` (`vitrifi.conformance/1`) with the target selection, adapter, analysis fingerprints, diagnostics and scoped results. `check` and ordinary workspace reads do not record conformance. Local cache writes are best effort.

`verify` records authored `.vitrifi/evidence.json` or `.vitrifi/java-evidence.json`; a successful target verification additionally binds `.vitrifi/target-execution.json` to that exact report and session. A `forbid` policy requires both matching coverage and an exercised invocation. `no_effect_on_error` requires a thrown invocation and `no_effect_on_rejection` requires a workflow rejection. A returned invocation alone is insufficient. Standalone traces cannot promote a claim.

`workflow prove` checks its certificate before publication and records a scoped `.vitrifi/proof-check-*.json` receipt. For an existing certificate, use `vitrifi workflow proof-check change.proof.json --base HEAD --record` with the appropriate baseline. Plain `proof-check` remains read-only. A certificate alone stays unchecked. The workspace rechecks the actual Git endpoints, current proof implementation, complete contextual file inventory (including ignored source resources), local dependencies and abstract laws. It does not recompile Java, probe the JVM or rerun test commands. Run full `proof-check` in CI to validate the selected toolchain.

## Trust and freshness

Receipts are **unsigned local records**, not authentication. Checksums detect incidental editing, not a party who can replace records and recompute hashes. Recreate evidence in a trusted checkout with trusted runners. Never treat a recorded success flag as a proof. Workspace fingerprints cover nonignored files; even unrelated changes can conservatively invalidate records. Target selection, source membership and Java analysis inputs receive additional checks. Ordinary workspace reads do not follow arbitrary external dependencies named by records: external or symlinked analyzer/classpath inputs and directory classpaths withhold promotion. Use project-local ordinary files for offline assurance, or run explicit `evidence --java` and `proof-check` for broader toolchain checks.
