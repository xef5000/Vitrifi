# Adopt Vitrifi in an existing repository

Use the `vitrifi` executable from your repository root, or pass `--root DIR`. Add `--json` for machine-readable results. Start with read-only commands:

```sh
vitrifi doctor
vitrifi languages
vitrifi scan
vitrifi scan src/orders
```

`doctor` reports the CLI version, local Git metadata, skill, default pre-commit hook and lock file presence, and source/spec counts. Presence is not validation: it does not execute a hook, verify a pin or certify a toolchain. `languages` lists the built-in syntax adapters and file extensions, not runtime coverage. `scan [DIR|SOURCE]` inventories recognized source paths by extension and `.vitrifi` files. It uses compiler discovery (including Git ignores for untracked files), not a call graph or an ownership assertion. No host program, package manager or test command is run.

`doctor --json` also reports `skill_status`, `hook_status`, `advice`, workflow/target counts and `java` prerequisites. For Java modules, run it with `--root` pointing to the module. It checks for `java` (`VITRIFI_JAVA`, then `JAVA_HOME/bin`, then `PATH`), `javac`, Maven (`mvn`), wrapper and POM files, Java sources under `src/main/java`, and a local analyzer (`VITRIFI_JAVA_ANALYZER` or the CLI default under the current directory). It checks `target/vitrifi-classpath.txt` and counts missing local entries, resolving relative entries from the module root. This probe handles up to 2 MB and 4096 entries. It does not download dependencies, run version commands, inspect JAR contents or test Maven's cache. Missing optional tools are advisory, not a failing exit status.

**Offline workflow:** `scan` identifies `workflows` and `targets` separately within `specs`. Start with `vitrifi workflow lint` without Java. For `vitrifi workflow check`, prepare a trusted full JDK 21+, analyzer JAR and dependency classpath in advance. Maven is not needed to check prebuilt inputs. Doctor probes defaults and environment variables; use `--java-analyzer`, `--classpath-file` and `--source-root` on analysis commands for other layouts. See [compiled workflows](workflows.md) and [Java setup](java-spring.md) before running any build or verification command.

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

### Manage the pre-commit hook separately

```sh
vitrifi hook list
vitrifi hook install --dry-run
vitrifi hook install
vitrifi hook uninstall --dry-run
vitrifi hook uninstall
```

`hook install` and `setup --hooks` request the same local `.git/hooks/pre-commit`. It runs `vitrifi vet` on the **working tree**, not a snapshot of the index. Put the executable on the hook's `PATH`. An existing hook is left alone, not chained or made executable. `list` reports `absent`, `installed`, `modified`, `not executable` (Unix) or `unavailable` with a reason. Uninstall accepts only a regular file identical in content to the bundled script, even if its executable bit was lost. Preview either change with `--dry-run`. No hook command edits the agent skill, Git config or parent directories on removal. For linked worktrees, custom `core.hooksPath`, symlinked destinations or an existing hook manager, integrate the command yourself instead.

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
