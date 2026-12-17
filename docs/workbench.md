# Architecture workbench

```sh
vitrifi report --root examples/checkout --out ../architecture.html
vitrifi report --root examples/checkout --feature Checkout.Discounts > review.html
vitrifi serve --root examples/checkout --port 7878 --base HEAD
```

`report` writes deterministic, self-contained HTML to stdout or `--out` (relative to `--root`; replaces an existing file). Keep reports outside the workspace or in an ignored directory: adding a nonignored file can make recorded evidence stale. Open the HTML directly in a modern browser. No network or server is required. Without JavaScript, expand **Full workspace snapshot** for the JSON.

`serve` prints a loopback URL. Open that exact address; `--port 0` chooses an available port. Stop with Ctrl+C. Only `GET /` and `GET /snapshot.json` with the printed Host are accepted; neither serves arbitrary files. The tab requests a fresh snapshot three seconds after each poll, preserving the feature, search, section and graph node. A failed refresh leaves the last view visible with a warning; retries are automatic. A disappeared feature stays selected as absent until it returns or you reset. The single-client server scans on demand, shares results for one second, and limits headers to 16 KiB and live JSON to 16 MiB. Large analyses, especially Git comparisons, can delay refreshes. This is not an authenticated service: other local users can access it. Do not forward the port.

Both commands support `--feature NAME` (an exact initial selection, not redaction) and `--base REF` (structural comparison against the Git merge base; requires local history). The full workspace, including comparison details, is present even with a filter. Treat it like project data.

## Reviewing a feature

1. Choose a feature to scope the cards, graph and records. The workspace status remains global. **Search records** and **Show** narrow the record list. **Reset** clears all filters. Press Enter or Space to expand a row.
2. **Ladder** opens the underlying assurance rows, including provenance, evidence freshness, limits and suggested next steps. **Evidence gaps** lists declared-only, non-passing or stale ladder claims alongside non-passing runtime summaries and workspace evidence records. Decisions are rationale, not verification claims. Workspace-wide records and limitations remain visible for context. Compare **Claims**, **Diagnostics**, **Unknowns** and **Risks** before drawing conclusions.
3. Expand **Architecture graph**. Choose an endpoint to inspect its neighbors or an arrow for the underlying relationship and location. **Find** searches across all features and sections. Absence of a link does not establish isolation.
4. **Decision rationale** shows the context, decision, consequences and recorded alternatives. With `--base`, open **Changes & review hints** for declaration changes, severity, before/after values and hints. Reset to include removed features and changes outside the current feature's paths. Hints describe declared changes, not reachable runtime capabilities.

The workbench reads local data; it never runs verification commands. Missing or stale evidence is not a pass. A successful report exit means the report was generated, not that checks passed.
