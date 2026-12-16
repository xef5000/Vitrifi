# Architecture workbench

```sh
vitrifi report --root examples/checkout --out ../architecture.html
vitrifi report --root examples/checkout > review.html
vitrifi serve --root examples/checkout --port 7878
```

The first command writes `examples/architecture.html` (relative paths resolve under `--root`; existing files are replaced). Keep reports outside the selected workspace or in an ignored directory: adding a nonignored file immediately makes previously recorded evidence stale. Without `--out`, the HTML goes to stdout. Open it directly in a modern browser. Styles, script and the entire workspace snapshot are embedded; there are no network dependencies. Treat the file like project data, even when only one feature is visible. Without JavaScript, expand **Full workspace snapshot** to read the JSON.

`serve` prints a loopback URL. Open that exact URL; `--port 0` chooses an available port. Only `GET /` serves the startup snapshot, never source files. Restart after edits; stop with Ctrl+C. This is a single-client preview, not an authenticated service. Other local users can access it. Do not forward the port.

Search for `applyCoupon` and expand its feature to inspect declared effects. Select **Relationships** to inspect matching edges and their provenance. Use **Find** on an endpoint to search across all sections again. **Reset** clears both filters. All controls work by keyboard; press Enter or Space on a row to expand it.

Select **Claims** and expand a requirement to compare its status with the checks that cover it. Missing or stale evidence is not a pass. Check **Diagnostics**, **Unknowns**, **Risks** and **Limitations** alongside **Assurance** and **Evidence**. An absent relationship is not proof of isolation. The workbench displays recorded information; it does not run verification commands or establish that the architecture passes. A successful report exit means the report was generated, not that checks passed.
