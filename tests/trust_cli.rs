use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}
fn commit(root: &Path, message: &str) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", message]);
}
fn cli(root: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{args:?} {output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}
const FIRST: &str = "feature Cart { export type Item; resource Store; }";
const SAME: &str = "// notes\nfeature Cart { resource Store;\n  export type Item; }";
const CHANGED: &str = "feature Cart { type Item; resource Store; }";

#[test]
fn lock_is_read_only_until_accepted_and_checks_the_whole_root() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("cart.vitrifi"), FIRST).unwrap();
    cli(root, &["pin"], 3);
    cli(root, &["check", "--pinned"], 3);
    assert!(!root.join("vitrifi.lock").exists());
    cli(root, &["pin", "--accept"], 0);
    let lock = fs::read(root.join("vitrifi.lock")).unwrap();
    fs::write(root.join("cart.vitrifi"), SAME).unwrap();
    let formatting = cli(root, &["pin", "--check"], 3);
    assert_eq!(formatting["diagnostics"][0]["code"], "SPEC_EDIT_UNACCEPTED");
    assert_eq!(
        formatting["diagnostics"][0]["location"]["path"],
        "cart.vitrifi"
    );
    fs::write(root.join("cart.vitrifi"), FIRST).unwrap();
    cli(root, &["pin", "--check"], 0);
    cli(root, &["check", "--pinned"], 0);
    fs::write(root.join("other.vitrifi"), "feature Other {}").unwrap();
    let drift = cli(root, &["check", "cart.vitrifi"], 3);
    assert_eq!(drift["changes"][0]["change"], "added");
    cli(root, &["check", "--allow-spec-edit"], 0);
    fs::remove_file(root.join("cart.vitrifi")).unwrap();
    assert_eq!(cli(root, &["pin"], 3)["changes"][0]["change"], "removed");
    assert_eq!(fs::read(root.join("vitrifi.lock")).unwrap(), lock);
}

#[test]
fn strict_uses_the_fork_point_even_after_repin_or_lock_removal() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let app = root.join("app");
    fs::create_dir(&app).unwrap();
    fs::write(app.join("cart.vitrifi"), FIRST).unwrap();
    cli(&app, &["pin", "--accept"], 0);
    commit(root, "approved");
    let fork = git(root, &["rev-parse", "HEAD"]);
    git(root, &["checkout", "-qb", "upstream"]);
    fs::write(app.join("upstream.vitrifi"), "feature Other {}").unwrap();
    commit(root, "independent change");
    git(root, &["checkout", "-qb", "topic", &fork]);
    cli(&app, &["check", "--strict", "--base", "upstream"], 0);
    fs::write(app.join("vitrifi.lock"), "{}").unwrap();
    assert_eq!(
        cli(&app, &["check", "--strict", "--base", "upstream"], 3)["changes"][0]["path"],
        "vitrifi.lock"
    );
    fs::remove_file(app.join("vitrifi.lock")).unwrap();
    assert_eq!(
        cli(&app, &["check", "--strict", "--base", "upstream"], 3)["changes"][0]["change"],
        "removed"
    );
    fs::write(app.join("cart.vitrifi"), CHANGED).unwrap();
    cli(&app, &["pin", "--accept"], 0);
    commit(root, "candidate");
    let delta = cli(&app, &["diff", "--base", "upstream"], 0);
    assert_eq!(delta["base"], fork);
    assert_eq!(delta["changes"].as_array().unwrap().len(), 1);
    assert_eq!(delta["changes"][0]["declaration"], "type Item");
    assert_eq!(delta["changes"][0]["after"]["public"], false);
    assert_eq!(delta["changes"][0]["severity"], "breaking");
    cli(&app, &["check", "--pinned", "--base", "upstream"], 3);
    cli(&app, &["diff", "--base", "--help"], 2);
    cli(&app, &["diff", "--base", "missing-ref"], 2);
}

#[test]
fn history_filters_literal_deleted_paths_and_skips_formatting() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = "[cart].vitrifi";
    fs::write(root.join(path), FIRST).unwrap();
    commit(root, "created");
    fs::write(root.join(path), SAME).unwrap();
    fs::write(root.join("c.vitrifi"), "feature Other {}").unwrap();
    commit(root, "formatting and another file");
    fs::remove_file(root.join(path)).unwrap();
    commit(root, "retired");
    let history = cli(root, &["history", path], 0);
    let entries = history["history"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["subject"], "retired");
    assert_eq!(entries[0]["changes"][0]["change"], "removed");
    assert_eq!(entries[1]["subject"], "created");
    assert_eq!(
        cli(root, &["history"], 0)["history"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    cli(root, &["history", "../outside.vitrifi"], 2);
}

#[test]
fn base_gate_without_a_lock_tracks_additions_and_deletions_before_parsing() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("cart.vitrifi"), FIRST).unwrap();
    commit(root, "no lock yet");
    cli(root, &["check", "--strict", "--base", "HEAD"], 0);
    fs::remove_file(root.join("cart.vitrifi")).unwrap();
    fs::write(root.join("new.target.vitrifi"), "unfinished edit").unwrap();
    let drift = cli(root, &["check", "--strict", "--base", "HEAD"], 3);
    assert_eq!(drift["changes"][0]["change"], "removed");
    assert_eq!(drift["changes"][1]["change"], "added");
    assert_eq!(
        drift["diagnostics"][1]["location"]["path"],
        "new.target.vitrifi"
    );
    assert_eq!(drift["executed"], false);
}

#[test]
fn generated_views_are_not_approvals_or_an_escape_for_authored_specs() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let marker = vitrifi::derived::GENERATED_MARKER;
    fs::write(root.join("cart.vitrifi"), FIRST).unwrap();
    fs::write(root.join("view.vitrifi"), format!("{marker}\nold snapshot")).unwrap();
    cli(root, &["pin", "--accept"], 0);
    commit(root, "approved with generated view");
    fs::write(root.join("view.vitrifi"), format!("{marker}\nregenerated")).unwrap();
    cli(root, &["pin"], 0);
    cli(root, &["pin", "--base", "HEAD"], 0);
    assert_eq!(
        cli(root, &["diff", "--base", "HEAD"], 0)["status"],
        "unchanged"
    );
    fs::write(root.join("cart.vitrifi"), format!("{marker}\n{FIRST}")).unwrap();
    for args in [&["pin"][..], &["check", "--strict", "--base", "HEAD"]] {
        let report = cli(root, args, 3);
        assert_eq!(report["changes"][0]["path"], "cart.vitrifi");
        assert_eq!(report["changes"][0]["change"], "removed");
    }
    let diff = cli(root, &["diff", "--base", "HEAD"], 0);
    assert_eq!(diff["changes"][0]["change"], "removed");
    fs::write(root.join("cart.vitrifi"), FIRST).unwrap();
    for dialect in ["target", "workflow", "decision"] {
        fs::write(root.join(format!("cart.{dialect}.vitrifi")), marker).unwrap();
    }
    let report = cli(root, &["pin"], 3);
    assert_eq!(report["changes"].as_array().unwrap().len(), 3);
}

#[test]
fn gated_verify_refuses_transitive_checks_outside_the_inventory() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir(root.join("features")).unwrap();
    fs::create_dir(root.join("vendor")).unwrap();
    fs::write(root.join(".gitignore"), "/executed\n").unwrap();
    fs::write(
        root.join("app.vitrifi"),
        r#"use "features/cart.vitrifi" as Cart; feature App {}"#,
    )
    .unwrap();
    fs::write(
        root.join("features/cart.vitrifi"),
        r#"use "../vendor/rules.vitrifi" as Rules; feature Cart {}"#,
    )
    .unwrap();
    let rules = root.join("vendor/rules.vitrifi");
    fs::write(&rules, "feature Rules {}").unwrap();
    cli(root, &["pin", "--accept"], 0);
    commit(root, "pin discoverable files");
    fs::write(
        &rules,
        r#"feature Rules {
        requirement Covered "Should not run";
        check Behavior {
            run ["touch", "executed"];
            cwd "..";
            covers [Covered];
            timeout 5;
        }
    }"#,
    )
    .unwrap();
    for args in [
        &["verify", "app.vitrifi", "--pinned"][..],
        &["verify", "app.vitrifi", "--strict", "--base", "HEAD"],
        &["verify", "app.vitrifi"],
    ] {
        let report = cli(root, args, 3);
        assert_eq!(report["changes"][0]["change"], "uncovered_import");
        assert_eq!(
            report["diagnostics"][0]["location"]["path"],
            "vendor/rules.vitrifi"
        );
        assert!(!root.join("executed").exists());
    }
    fs::rename(&rules, root.join("features/rules.vitrifi")).unwrap();
    fs::write(
        root.join("features/cart.vitrifi"),
        r#"use "./rules.vitrifi" as Rules; feature Cart {}"#,
    )
    .unwrap();
    cli(root, &["pin", "--accept"], 0);
    cli(root, &["verify", "app.vitrifi", "--pinned"], 0);
    assert!(root.join("executed").exists());
}

#[test]
fn highlights_new_grants_and_removed_prohibitions() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = root.join("Checkout.target.vitrifi");
    let initial = include_str!("../examples/polyglot/Checkout.target.vitrifi");
    fs::write(&path, initial).unwrap();
    commit(root, "approved");
    fs::write(
        &path,
        initial
            .replace("[db.read Orders]", "[db.read Orders, db.write Orders]")
            .replace("forbid [db.write Orders];", ""),
    )
    .unwrap();
    let value = cli(root, &["diff", "--base", "HEAD"], 0);
    let hints = value["changes"][0]["review_hints"].as_array().unwrap();
    assert!(hints
        .iter()
        .any(|h| h["field"] == "effects" && h["change"] == "granted"));
    assert!(hints
        .iter()
        .any(|h| h["field"] == "policies" && h["change"] == "removed"));
}

#[test]
fn diff_gates_independent_contract_and_authority_changes() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = root.join("checkout.vitrifi");
    let initial = r#"feature Checkout {
        requirement Owner "Only the owner may submit";
        resource Carts;
        export operation submit(actor: String) -> String {
            purpose "Submit a cart";
            bind python "checkout.py" symbol "submit";
            effects [read Carts];
            requires [Owner];
        }
        check VerifyOwner {
            run ["python", "verify.py"];
            cwd ".";
            timeout 10;
            covers [Owner];
        }
    }"#;
    fs::write(&path, initial).unwrap();
    commit(root, "owner restriction");
    let gate = |level, code| cli(root, &["diff", "--base", "HEAD", "--fail-on", level], code);
    assert!(gate("any", 0)["severity"].is_null());
    fs::write(&path, initial.replace("Submit a cart", "Submit the cart")).unwrap();
    assert_eq!(gate("any", 3)["severity"], "editorial");
    gate("widening", 0);
    fs::write(&path, initial.replace("read Carts", "")).unwrap();
    assert_eq!(gate("widening", 0)["severity"], "narrowing");
    gate("breaking", 0);
    let incompatible = initial.replace("actor: String", "actor: Int");
    fs::write(&path, &incompatible).unwrap();
    assert_eq!(gate("widening", 0)["severity"], "breaking");
    gate("breaking", 3);
    fs::write(&path, incompatible.replace("requires [Owner];", "")).unwrap();
    let both = gate("breaking", 3);
    assert_eq!(both["changes"][0]["severity"], "widening");
    gate("widening", 3);
    for weakened in [
        initial.replace("Only the owner", "Anyone"),
        initial.replace("covers [Owner]", "covers []"),
        initial.replace("verify.py", "other.py"),
        initial.replace("checkout.py", "other.py"),
    ] {
        fs::write(&path, weakened).unwrap();
        assert_eq!(gate("widening", 3)["severity"], "widening");
    }
    gate("unknown", 2);
}

#[test]
fn target_coverage_loss_gates_even_when_lint_would_reject_the_target() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = root.join("Checkout.target.vitrifi");
    let initial = include_str!("../examples/polyglot/Checkout.target.vitrifi");
    fs::write(&path, initial).unwrap();
    commit(root, "checkout coverage");
    let gate = || {
        cli(
            root,
            &["diff", "--base", "HEAD", "--fail-on", "widening"],
            3,
        )
    };
    fs::write(&path, initial.replace("cover python \"checkout.py\";", "")).unwrap();
    assert_eq!(gate()["changes"][0]["declaration"], "covers");
    fs::remove_file(&path).unwrap();
    let result = gate();
    for key in ["boundary Api", "operation preview", "covers"] {
        assert!(result["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["declaration"] == key && c["severity"] == "widening"));
    }
}

#[test]
fn workflow_guards_and_rejection_policies_are_independent_of_effects() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = root.join("Checkout.workflow.vitrifi");
    let initial = include_str!("../examples/workflow-checkout/src/main/java/dev/vitrifi/example/checkout/Checkout.Discounts.workflow.vitrifi");
    fs::write(&path, initial).unwrap();
    commit(root, "guarded checkout");
    for (edit, field) in [
        (initial.replace("if owner", "if true"), "body"),
        (
            initial.replace("no_effect_on_rejection [write Carts];", ""),
            "no_effect_on_rejection",
        ),
        (
            initial.replace(
                "effects [read Carts];",
                "effects [read Carts, write Carts];",
            ),
            "effects",
        ),
    ] {
        fs::write(&path, edit).unwrap();
        let result = cli(
            root,
            &["diff", "--base", "HEAD", "--fail-on", "widening"],
            3,
        );
        assert_eq!(result["changes"][0]["review_hints"][0]["field"], field);
    }
}

#[test]
fn losing_a_deny_all_boundary_and_granting_access_both_widen() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = root.join("payments.vitrifi");
    let restricted = r#"boundary Web ["public/*.py", "app.py"] allows [];"#;
    let initial =
        format!(r#"feature Payments {{ {restricted} boundary Ledger ["ledger.py"] allows []; }}"#);
    fs::write(&path, &initial).unwrap();
    commit(root, "disallow imports");
    for edit in [
        initial.replace(restricted, ""),
        initial.replace(r#", "app.py""#, ""),
        initial.replacen("allows []", "allows [Ledger]", 1),
    ] {
        fs::write(&path, edit).unwrap();
        let report = cli(
            root,
            &["diff", "--base", "HEAD", "--fail-on", "widening"],
            3,
        );
        assert_eq!(report["changes"][0]["declaration"], "boundary Web");
    }
}

#[test]
fn redirecting_a_resource_kind_without_changing_its_literal_trips_both_gates() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = root.join("Checkout.target.vitrifi");
    let initial = include_str!("../examples/polyglot/Checkout.target.vitrifi").replace(
        "resource Orders",
        r#"resource Audit table "audit"; resource Orders"#,
    );
    fs::write(&path, &initial).unwrap();
    commit(root, "database audit");
    fs::write(&path, initial.replace("Audit table", "Audit topic")).unwrap();
    for gate in ["breaking", "widening"] {
        let report = cli(root, &["diff", "--base", "HEAD", "--fail-on", gate], 3);
        let item = &report["changes"][0];
        assert_eq!(item["declaration"], "resource Audit");
        assert!(item["review_hints"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hint| hint["field"] == "kind" && hint["severity"] == gate));
    }
}
