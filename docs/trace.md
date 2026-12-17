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

## Version 2: file-bound observations

The [Python context manager](../integrations/trace/vitrifi_trace.py) and
[Node async wrapper](../integrations/trace/vitrifi_trace.cjs) use only standard
libraries. Run the host separately, then evaluate its output offline:

```sh
d=examples/runtime-trace/v2
python3 -B "$d/orders.py" > "$d/orders.trace.json"
cargo run -- trace orders.trace.json --root "$d" --target Orders.target.vitrifi --json
node "$d/catalog.cjs" > "$d/catalog.trace.json"
cargo run -- trace catalog.trace.json --root "$d" --target Catalog.target.vitrifi --json
```

Both examples should report `observed`. Add `--late-rejection` to either **host**
command and replay to see `failed`: the operation attempted a SQLite write or file
read before rejecting. Editing a covered source or target after a clean capture
instead yields `stale` if the target remains valid. Recapture rather than editing
the digests. The original `host.py` and `sample.trace.json` remain v1.

Construct `Recorder(root, targets, sources)` (with `new` in Node) before the
scenario. Supply trusted configuration paths, relative to that root. Pass the
provided `attempt(action, resource)` callback through to effect sites; invoke it
**before** calling the driver. The wrapper records success or an error, classifies
a supplied business exception class as rejection, and propagates exceptions.
Await Node invocations and all their effects. Serialize `report("complete")` only
once all calls have finished and logging is intact. Use `report("incomplete")`
if events could be missing, `report("failed")` for recorder or harness failure.
An expected application error is an invocation outcome, not a recorder failure.
These shims accumulate calls in memory; they cannot recover a killed process.

Version 2 uses the same `invocations` as v1 and requires this additional top-level
`capture` object (schematic digests; replace with 64 lowercase hex characters):

```json
{
  "version": 2,
  "capture": {
    "state": "complete",
    "targets": [{"path": "Orders.target.vitrifi", "sha256": "<target file digest>"}],
    "sources": [{"path": "orders.py", "sha256": "<host file digest>"}]
  },
  "invocations": []
}
```

Hash the exact bytes at capture time. List each selected target and each native
`cover` file once using root-relative `/` paths without `.` or `..` segments.
Duplicates and malformed entries are invalid. The reader compares only selected
targets and their covered files, not arbitrary paths supplied by a producer.
Missing entries are gaps. Extra entries, changed bytes and unavailable covered
files are stale. Java targets name classes rather than files: v2 reports a gap
instead of guessing a class-to-source mapping. V1 Java effect checks still work.

## Version 1 and shared invocation fields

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

## Results

The reader checks attempts even if a capture is partial or stale. Precedence is
`failed` over `stale` over `incomplete`; JSON retains `violations`, `stale` and
`gaps` together. All reports are untrusted (`trusted: false`).

- `observed` (exit 0): supplied observations match, without known coverage gaps.
- `incomplete` (exit 1): missing coverage or identity, unknown outcome or incomplete capture.
- `stale` (exit 1): recorded files do not match the selected inputs.
- `failed` (exit 1): a policy/operation mismatch or producer failure was reported.
- Invalid inputs or targets exit 2. Invocation and effect positions start at 1.

The JSON report includes target and trace digests for identification, not
attestation. Capture completeness and attribution are producer claims. The
reader cannot detect fabrication, prove freshness of events (v1 has no input
identity at all), validate dependency or data file changes, check actual runtime
source bindings, establish final database state, or infer unseen paths.
An observation is not a proof, static conformance or a substitute for `verify`.
