# Checking runtime observations

`vitrifi trace FILE --target FILE.target.vitrifi [--target ...] [--root DIR] [--json]`
reads a language-neutral JSON capture and explicitly selected [authored targets](targets.md).
Paths are relative to the root. It does not run the host, an analyzer or a command,
and never creates verification evidence. For example, from the repository root:

```sh
cargo run -- trace sample.trace.json --root examples/runtime-trace --target Checkout.target.vitrifi --json
```

The [example host](../examples/runtime-trace/host.py) records an attempted SQLite
insert before calling the driver and captures a business rejection separately.
To reproduce the sample yourself, run `python3 examples/runtime-trace/host.py`.
Vitrifi only sees the [JSON](../examples/runtime-trace/sample.trace.json), not the code.
This fixture demonstrates observation checks only: native instrumentation calls
can remain unresolved in static analysis.

## Version 1

```json
{
  "version": 1,
  "invocations": [
    {
      "feature": "Checkout", "operation": "submit",
      "outcome": "rejection", "complete": true, "effects": []
    }
  ]
}
```

All fields are required; unknown fields are rejected. Use exact target feature
and operation names, not native method names. Report **each** effect attempt,
including retries, failures and rollbacks, in execution order in `effects`, e.g.
`{"action":"db.write","resource":"Orders"}`. Use the parsed target action
(Java `write`, native `db.write`) and logical resource name. Do not include
arguments, query text, credentials or return values.

`success` is a normal return, `error` an exceptional exit and `rejection` an
exceptional business rejection. Use `unknown` for an unclassified exit. Set
`complete` false if attempts may be missing. Every reported effect must be
permitted, even in partial captures. `forbid` always applies; `no_effect_on_error`
applies to errors including rejections; `no_effect_on_rejection` only to rejections.
Coverage requires at least one complete known invocation per selected operation
and a matching complete outcome for every policy. An ordinary error cannot cover
a rejection. An unselected operation is a mismatch, not additional coverage.

- `observed` (exit 0): supplied observations match, without known coverage gaps.
- `incomplete` (exit 1): missing coverage, unknown outcome or incomplete capture.
- `failed` (exit 1): a mismatch was observed; gaps are still reported.
- Invalid inputs or targets exit 2. Invocation and effect positions start at 1.

The JSON report includes target and trace digests for identification, not
attestation. Capture completeness and attribution are producer claims. The
reader cannot detect fabricated or stale events, validate dependencies or
source bindings, establish final database state, or infer unseen paths.
An observation is not a proof, static conformance or a substitute for `verify`.
