# Adopt Vitrifi in an existing repository

Use the `vitrifi` executable from your repository root, or pass `--root DIR`. Add `--json` for machine-readable results. Start with read-only commands:

```sh
vitrifi doctor
vitrifi languages
vitrifi scan
vitrifi scan src/orders
```

`doctor` reports the CLI version, local Git metadata, skill, default pre-commit hook and lock file presence, and source/spec counts. Presence is not validation: it does not execute a hook, verify a pin or certify a toolchain. `languages` lists the built-in syntax adapters and file extensions, not runtime coverage. `scan [DIR|SOURCE]` inventories recognized source paths by extension and `.vitrifi` files. It uses compiler discovery (including Git ignores for untracked files), not a call graph or an ownership assertion. No host program, package manager or test command is run.

## Start small

```sh
vitrifi draft src/orders
vitrifi check src/orders/feature.vitrifi
vitrifi map
vitrifi contract src/orders/cart.py
```

`draft [DIR|SOURCE]` creates **one new** `feature.vitrifi` inside the directory, or beside the named file. The default scope is the repository root. Choose a small, unowned area. The draft lists the current supported files as literal paths in a single [boundary](language.md#boundary-and-allows-permitted-implementation-imports). It does not claim operations, requirements, effects or test results. Review the temporary feature identity and the empty `allows` list: imports outside the selected files, overlapping ownership or host syntax errors may require attention before checks pass. New files do not join automatically. Repeating `draft` refuses to replace the file; refine it by hand.

Use paths inside the root without symlinks or `..`. Drafting requires readable UTF-8 inputs within the compiler's 2 MB per-file limit and an output directory without glob metacharacters. Empty selections are rejected.

## Optional agent and Git integration

```sh
vitrifi setup
vitrifi setup --hooks
```

`setup` installs `.agents/skills/vitrifi/SKILL.md` locally. Review and commit it if appropriate. Re-running setup preserves existing files, including local edits. It does not change Git configuration, stage files, run verification or accept a pin.

Only `--hooks` requests a local `.git/hooks/pre-commit`. It runs `vitrifi vet` on the **working tree**, not a snapshot of the index. Put the executable on the hook's `PATH`. An existing hook is left alone, not chained. For linked worktrees, custom hook paths or an existing hook manager, add the command yourself instead. Remove the hook manually only if setup created it and you have checked for edits.

### Manage the project skill separately

```sh
vitrifi skill list
vitrifi skill show
vitrifi skill install --dry-run
vitrifi skill install
vitrifi skill uninstall --dry-run
vitrifi skill uninstall
```

`list` reports whether the project skill is absent, installed or modified. `show` prints the bundled Markdown, never local edits. `install` uses the same file as `setup` and preserves existing content. `uninstall` removes only a regular file byte-for-byte identical to the current bundled skill. Even a newline change or a different release’s template prevents removal. Neither command follows symlinks, changes hooks or deletes parent directories. `--dry-run` performs the same checks without writing.

Review contract changes with `vitrifi diff --base REF` (replace `REF` with your review base). Use `vitrifi pin --check` to compare a lock and `vitrifi check --pinned` to require it. Only `vitrifi pin --accept` records an approved baseline; do not delegate acceptance to an automated setup or hook.
