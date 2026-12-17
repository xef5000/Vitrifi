mod support;
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn cli(root: &Path, args: &[&str], expected: i32) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(expected),
        "{args:?}: {} {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    String::from_utf8(out.stdout).unwrap()
}
#[test]
fn ci_formats_preserve_failures_and_locations() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("bad, spec.vitrifi"), "feature Broken { ??? }").unwrap();
    let report: Value =
        serde_json::from_str(&cli(root, &["check", "--format", "sarif"], 1)).unwrap();
    let result = &report["runs"][0]["results"][0];
    assert_eq!(
        result["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "bad%2C%20spec.vitrifi"
    );
    assert!(result["partialFingerprints"]["vitrifi/v1"].is_string());
    assert!(cli(root, &["check", "--format", "github"], 1).contains("file=bad%2C spec.vitrifi"));
    assert!(cli(root, &["check", "--format", "junit"], 1).contains("<failure "));
    assert!(
        cli(root, &["check", "--format", "markdown"], 1).starts_with("## Vitrifi check: failed")
    );
}
#[test]
fn adoption_tracks_line_moves_added_and_fixed_findings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("example.vitrifi");
    let bad = "feature App { boundary UI [\"./absent/*.py\"] allows [Missing]; }";
    fs::write(&path, bad).unwrap();
    cli(root, &["check", "--update-baseline"], 1);
    let args = ["check", "--baseline", "vitrifi.baseline.json"];
    fs::write(&path, format!("\n\n{bad}")).unwrap();
    let old: Value = serde_json::from_str(&cli(root, &args, 0)).unwrap();
    assert_eq!(old["status"], "baselined");
    fs::write(root.join("another.vitrifi"), bad.replace("App", "Other")).unwrap();
    cli(root, &args, 1);
    fs::remove_file(root.join("another.vitrifi")).unwrap();
    fs::write(&path, "feature App {}").unwrap();
    let clean: Value = serde_json::from_str(&cli(root, &args, 0)).unwrap();
    assert!(clean["baseline"]["fixed"].as_u64().unwrap() > 0);
    cli(root, &["pin", "--accept"], 0);
    fs::write(&path, bad).unwrap();
    cli(root, &args, 3);
    cli(root, &["verify", "--baseline", "vitrifi.baseline.json"], 2);
}
#[test]
fn offline_reference_is_bundled_not_read_from_target() {
    let tmp = tempfile::tempdir().unwrap();
    let page: Value =
        serde_json::from_str(&cli(tmp.path(), &["doc", "targets", "--json"], 0)).unwrap();
    assert!(page["body"].as_str().unwrap().contains(".target.vitrifi"));
    cli(tmp.path(), &["doc", "../targets"], 2);
}

#[test]
fn skipped_analysis_cannot_be_baselined() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("Broken.target.vitrifi"),
        "target feature Broken {",
    )
    .unwrap();
    cli(root, &["check", "--update-baseline"], 1);
    assert!(!root.join("vitrifi.baseline.json").exists());
}

#[test]
fn pinned_verification_rejects_explicit_ignored_specs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("vendor")).unwrap();
    fs::write(root.join("vendor/hidden.vitrifi"), "feature Hidden {}").unwrap();
    cli(root, &["pin", "--accept"], 0);
    cli(root, &["verify", "vendor/hidden.vitrifi", "--pinned"], 3);
    assert!(!root.join(".vitrifi/verification-start.json").exists());
}

#[test]
fn impact_crosses_feature_boundaries_and_recommends_specific_checks() {
    let fixture = support::checkout();
    let root = fixture.path().to_path_buf();
    let result: Value = serde_json::from_str(&cli(
        &root,
        &["impact", "storage/repository.py", "--json"],
        0,
    ))
    .unwrap();
    assert!(result["affected"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| op == "Checkout.Discounts::submitCoupon"));
    assert_eq!(result["checks"][0], "Checkout.Discounts::Behavior");
    assert!(result["uncovered"]
        .as_array()
        .unwrap()
        .iter()
        .any(|req| req == "Checkout.Discounts::FormRestored"));
}

#[test]
fn native_failure_shows_the_accepted_decision_for_the_contract() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for file in [
        "Checkout.target.vitrifi",
        "Checkout.decision.vitrifi",
        "checkout.py",
    ] {
        fs::copy(Path::new("examples/polyglot").join(file), root.join(file)).unwrap();
    }
    fs::write(
        root.join("store.py"),
        "def load(db):\n    return db.execute('DELETE FROM orders')\n",
    )
    .unwrap();
    let report: Value = serde_json::from_str(&cli(root, &["conform", "--json"], 1)).unwrap();
    assert!(
        report["conformance"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "TARGET_FORBIDDEN_EFFECT"
                && d["why"][0]
                    .as_str()
                    .is_some_and(|s| s.contains("checkout.read-only"))),
        "{report}"
    );
}
