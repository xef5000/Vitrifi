use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

fn fixture() -> TempDir {
    fs::create_dir_all("target").unwrap();
    let dir = tempfile::tempdir_in("target").unwrap();
    fs::create_dir(dir.path().join("checkout")).unwrap();
    fs::write(dir.path().join("checkout/cart.py"), "").unwrap();
    dir
}

fn record(id: &str) -> Value {
    json!({"id":id, "title":"Keep previews read-only", "status":"accepted",
        "context":"Previews may be retried", "decision":"Read without reserving",
        "consequences":"Prices can change", "feature":"Checkout", "paths":["./cart.py"],
        "symbols":["Cart.preview"]})
}

fn write(dir: &Path, name: &str, data: &Value) {
    fs::write(
        dir.join(format!("checkout/{name}.decision.vitrifi")),
        data.to_string(),
    )
    .unwrap();
}

fn run(dir: &Path, args: &[&str], success: bool) -> Value {
    let root = dir.canonicalize().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
        .args(["--json", "--root"])
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn explains_by_id_feature_path_and_symbol_in_id_order() {
    let dir = fixture();
    let root = dir.path();
    write(root, "first", &record("ADR-2"));
    write(root, "second", &record("ADR-1"));
    for query in ["Checkout", "checkout/cart.py", "Cart.preview"] {
        let values = run(root, &["decisions", query], true);
        let records = values["decisions"].as_array().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["id"], "ADR-1");
        assert_eq!(records[0]["paths"], json!(["checkout/cart.py"]));
    }
    let selected = run(root, &["decisions", "ADR-2"], true);
    assert_eq!(selected["decisions"].as_array().unwrap().len(), 1);
    assert_eq!(
        selected["decisions"][0]["context"],
        "Previews may be retried"
    );
    assert!(run(root, &["decisions", "missing"], false)["error"].is_string());
}

#[test]
fn rejects_malformed_records_even_when_querying_another_id() {
    let dir = fixture();
    let root = dir.path();
    write(root, "one", &record("ADR-1"));
    for (key, value, expected) in [
        ("id", json!("ADR-1"), "duplicate"),
        ("status", json!("maybe"), "status"),
        ("context", json!(" "), "context"),
        ("typo", json!(true), "unknown field"),
        ("paths", json!(["../../file"]), "escapes"),
        ("paths", json!(["missing.py"]), "not found"),
        ("supersedes", json!(["none"]), "unknown superseded"),
    ] {
        let mut other = record("ADR-2");
        other[key] = value;
        write(root, "two", &other);
        let result = run(root, &["decisions", "ADR-1"], false);
        assert!(
            result["error"].as_str().unwrap().contains(expected),
            "{result}"
        );
    }
}

#[test]
fn validates_replacement_chains_and_detects_cycles() {
    let dir = fixture();
    let root = dir.path();
    let mut old = record("Old");
    old["status"] = json!("superseded");
    write(root, "old", &old);
    assert!(run(root, &["decisions"], false)["error"]
        .as_str()
        .unwrap()
        .contains("no replacement"));
    let mut new = record("New");
    new["supersedes"] = json!(["Old"]);
    write(root, "new", &new);
    run(root, &["decisions"], true);
    old["supersedes"] = json!(["New"]);
    new["status"] = json!("superseded");
    write(root, "new", &new);
    write(root, "old", &old);
    assert!(run(root, &["decisions"], false)["error"]
        .as_str()
        .unwrap()
        .contains("cycle"));
}

#[test]
fn ordinary_lint_reports_invalid_decisions_before_target_discovery() {
    let dir = fixture();
    write(dir.path(), "bad", &json!(["not an object"]));
    let report = run(dir.path(), &["lint"], false);
    assert_eq!(report["diagnostics"][0]["code"], "INVALID_DECISION");
    assert!(report["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("checkout/bad.decision.vitrifi"));
}
