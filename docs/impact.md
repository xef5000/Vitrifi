# From changed files to checks

```sh
vitrifi impact storage/repository.py --root examples/checkout
vitrifi impact domain/discounts.py --root examples/checkout --json
```

Use `contract FILE` for what applies locally. Use `impact FILE` for whom an edit might affect. Starting from operations bound to the file, Vitrifi walks declared `calls` edges backwards across feature imports, then follows `requires` and `ensures` to requirements and reverse `covers` edges to checks. A contract or boundary without a specific binding starts from the entire owning feature. Cycles terminate and each affected operation is reported once.

In the checkout example, changing persistence can affect `Checkout.Discounts::submitCoupon` through the application and domain layers. `Checkout.Discounts::Behavior` is a relevant check. `FormRestored` is uncovered: a passing domain test cannot establish browser behavior.

JSON includes `direct`, `feature_wide`, `affected`, `via` (one shortest route back toward a starting operation), `requirements`, `checks`, `uncovered`, and [candidate effects](effects.md) for supported source files. An unowned file can still have candidate effects. `null` means effect analysis isn't available for the file; an empty array means no recognized sites. This is not full runtime reachability, a substitute for checking the workspace, or permission to skip other tests. No test commands run. See [editor tools](protocols.md) for MCP and LSP integrations.
