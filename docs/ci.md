# Architecture gates in CI

Run a trusted build of Vitrifi, select the same `--root` as local development, and fetch enough Git history for a unique merge base. Review spec approval separately from implementation agreement. A typical change runs:

```sh
vitrifi diff --base origin/main
vitrifi check --strict --base origin/main --format github
vitrifi conform --target Checkout.target.vitrifi --format sarif > /tmp/checkout.sarif
```

`--strict --base` compares all discovered authored specs and the lock against the merge base, even when a target disappears. A change fails with **3**. Only a trusted owner-approval workflow should set `--allow-spec-edit` for that invocation. Protect `*.vitrifi`, `vitrifi.lock`, the baseline and CI configuration with CODEOWNERS and required reviews. After approval use `pin --accept` locally and commit the lock. A lock is not a signature. See [trust](trust.md) for selection rules.

`check` is not the same as `verify`: do not run unreviewed verification commands in a privileged job. The Java path needs the JDK and analyzer; configure them first. For explicit target sets repeat `--target` on the CLI. Run `workflow check` separately for compiled workflows. In a mixed tree use explicit authored entries as well; discovery preferentially checks targets.

## Formats and exits

Use `--format json|text|sarif|github|markdown|junit` on `check`, `lint`, `conform`, `verify`, `generate`, `review` and `evidence`. JSON retains the full native report; other formats summarize diagnostics or the overall failure. SARIF paths are relative to the selected root, not necessarily the Git top level. Use a repository-root check when uploading to code scanning. Exit codes: 0 success, 1 failed or incomplete check, 2 usage/tool error, 3 unaccepted spec change. Inspect evidence scope and freshness even when a command succeeds.

The local composite action runs an already installed CLI; it does not install dependencies or run verification. In other repositories, pin the action and CLI to an approved revision. Use a trusted workflow and checkout for the action itself. Example for a checkout with the action in its root:

```yaml
permissions:
  contents: read
  security-events: write
steps:
  - uses: actions/checkout@v4
    with:
      fetch-depth: 0
  # Provision a trusted vitrifi binary on PATH before this step.
  - uses: ./
    with:
      command: check
      base: origin/main
      format: sarif
      upload-sarif: 'true'
```

## Incremental adoption

```sh
vitrifi check --update-baseline
vitrifi check --baseline vitrifi.baseline.json --format markdown
```

The first run records eligible static debt **without** pardoning new findings in that run. An existing file must already be a compatible baseline for this command. Use `--baseline PATH` to select another file; paths resolve under `--root` unless absolute. Review the file before committing. Its counts use the diagnostic code, path and whitespace-normalized message, not the source position. A second occurrence still fails. JSON retains the original diagnostics and reports existing/new/fixed counts; `baselined` means no new eligible findings, not clean code. Refresh after fixing debt.

Only selected static findings can be baselined: authored boundary, reference and effect violations and selected target signature, inventory and dependency/effect differences in `conform`. Syntax, execution, evidence, drift, analysis gaps, and incomplete target `check` runs are not waivable. `lint` accepts the option for consistent reporting but never waives a syntax failure. Do not regenerate a baseline automatically in a pull request.
