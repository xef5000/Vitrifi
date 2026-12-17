# Vitrifi explainer

A standalone Vitrifi 0.4 explainer covering change review, polyglot analysis, Java/Spring workflows and algebraic proof certificates. Open `index.html` directly in a browser; no server, install, build step, remote fonts, or external scripts are required.

From the repository root on macOS:

```sh
open site/index.html
```

The page includes:

- A keyboard-accessible checkout walkthrough: contract → impact → assurance. Use Left/Right or Home/End on its tabs. Compare three saved evidence states with the radio controls. With JavaScript disabled all three panels remain readable, with the verified state shown.
- Local workbench, editor, agent and pull request commands, including the limits of syntax analysis, observations and proof.
- A typed workflow excerpt and a guide to the six authored/generated file roles.
- Five before/after architecture examples, including a write-before-rejection error caught before Java generation.
- An interactive guide to the analyzer-generated syntax from the original annotation-based checkout.
- Four proof cases: a certified flat-to-nested refactor, an extra action invocation, a changed rejection message and changed native business logic.
- The supported algebraic laws, pinned assumptions and practical proof limits, plus commands for the real Spring/H2 demonstration.

## Reproduce the review snapshots

From the repository root, use Rust and Python 3.10+ in a trusted checkout. Verification executes a declared test command; the other queries below do not. The browser never invokes the CLI.

```sh
cargo build --locked
export PATH="$PWD/target/debug:$PATH"
vitrifi contract storage/repository.py --root examples/checkout --json
vitrifi impact storage/repository.py --root examples/checkout --json
vitrifi assurance --root examples/checkout --json
vitrifi verify --root examples/checkout
vitrifi assurance --root examples/checkout --json
```

The first capture used a fresh fixture without `.vitrifi/` evidence. The impact view shows one `via` route and counts all seven affected operations. The assurance panel filters `ladder` to the six affected `Checkout.Discounts` requirements, not all workspace claims. After verification, `Behavior` covers four; `AuthenticatedActor` and `FormRestored` have no linked check. To reproduce the stale capture, use a disposable copy, append a comment to `storage/repository.py` after verification and query assurance again without rerunning tests. The old results become stale, not failed.

## Java examples

Interactive results are prewritten explanatory snapshots based on `scripts/test-compiled-workflow.py`, `scripts/test-workflow-proofs.py` and the Java mutation suites. They do not run Java or Vitrifi in the browser; terminal output is condensed. The proof report shows selected fields from an actual successful checker result. `PROOF_NOT_FOUND` means the supported search did not find a derivation, not a general proof of inequivalence.

Files:

- `index.html`: content and accessible page structure.
- `style.css`: responsive layout and local syntax colors.
- `app.js`: example switching, code highlighting, glossary, and clipboard behavior.
- `examples.js`: source excerpts and expected outcomes.
- `proofs.js`: baseline/candidate excerpts and expected certificate outcomes.
- `examples/Checkout.Discounts.vitrifi`: an unmodified copy of the generated `examples/spring-checkout` view for download.
- `examples/Checkout.Discounts.workflow.vitrifi` and `examples/Checkout.Discounts.target.vitrifi`: unmodified copies of the authored `examples/workflow-checkout` fixtures. Refresh downloads when their source fixtures change.

To host it, upload the contents of this directory to any static host. All assets use relative paths, so the page also works in a subdirectory. Deployment is optional. To publish only this static directory to the Shopify Quick site, run `quick deploy site vitrifi` from the repository root.
