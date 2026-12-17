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

fn cli(dir: &Path) -> Command {
    let root = dir.canonicalize().unwrap();
    let mut cli = Command::new(env!("CARGO_BIN_EXE_vitrifi"));
    cli.env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
        .arg("--root")
        .arg(root);
    cli
}

fn run(dir: &Path, args: &[&str], success: bool) -> Value {
    let output = cli(dir).arg("--json").args(args).output().unwrap();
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
    let history = run(root, &["why", "Old"], true);
    assert_eq!(history["decisions"][0]["superseded_by"], "New");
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

fn scoped_record() -> Value {
    json!({
        "id":"ADR-17", "title":"Keep previews read-only", "status":"accepted",
        "why":"Previews may be retried", "decision":"Read without reserving",
        "consequences":"Prices can change",
        "scope":{"feature":"Checkout", "paths":["./cart.py"], "symbols":["Cart.preview"]},
        "assumptions":[{"statement":"Prices are estimates", "revisit_when":"Prices are guaranteed"}],
        "tradeoffs":[{"benefit":"No inventory lock", "cost":"Item can sell out"}],
        "evidence":[{"path":"../test_cart.py", "description":"Retry regression", "anchor":"def test_retry("}]
    })
}

#[test]
fn why_finds_scoped_decisions_and_resolves_evidence_without_extending_scope() {
    let dir = fixture();
    let root = dir.path();
    write(root, "preview", &scoped_record());
    fs::write(
        root.join("test_cart.py"),
        "# Retry\n\ndef test_retry():\n    raise AssertionError()\n",
    )
    .unwrap();
    for query in [
        "Checkout",
        "checkout/cart.py",
        "Cart.preview",
        "test_cart.py",
    ] {
        let report = run(root, &["why", query], true);
        let item = &report["decisions"][0];
        assert_eq!(item["paths"], json!(["checkout/cart.py"]));
        assert_eq!(item["scope"]["paths"], item["paths"]);
        assert_eq!(item["feature"], "Checkout");
        assert_eq!(item["evidence"][0]["line"], 3);
        assert_eq!(item["evidence"][0]["path"], "test_cart.py");
    }
    let output = cli(root).args(["why", "ADR-17"]).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    for expected in [
        "Revisit when: Prices are guaranteed",
        "Cost: Item can sell out",
        "test_cart.py:3 — Retry regression",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn lint_catches_stale_or_ambiguous_evidence_and_invalid_scope() {
    let dir = fixture();
    let root = dir.path();
    write(root, "preview", &scoped_record());
    for (text, expected) in [
        (None, "not found"),
        (Some("def test_renamed():"), "stale evidence"),
        (
            Some("def test_retry():\n    def test_retry():"),
            "ambiguous evidence",
        ),
    ] {
        if let Some(text) = text {
            fs::write(root.join("test_cart.py"), text).unwrap();
        }
        let result = run(root, &["lint"], false);
        let error = &result["diagnostics"][0];
        assert_eq!(error["code"], "INVALID_DECISION");
        let message = error["message"].as_str().unwrap();
        assert!(
            message.contains(expected) && message.contains("test_cart.py"),
            "{message}"
        );
    }
    for (pointer, value, expected) in [
        ("/scope", json!({}), "scope"),
        ("/scope/paths", json!(["missing.py"]), "missing.py"),
        (
            "/evidence/0",
            json!({"path":"cart.py", "description":"Retry", "line":99}),
            "unknown field",
        ),
        ("/scope/paths", json!(["cart.py", "./cart.py"]), "duplicate"),
        ("/evidence/0/path", json!("../../outside"), "escapes"),
        ("/assumptions/0/revisit_when", json!(" "), "revisit_when"),
        ("/tradeoffs/0/cost", json!(" "), "cost"),
    ] {
        let mut item = scoped_record();
        *item.pointer_mut(pointer).unwrap() = value;
        write(root, "preview", &item);
        let result = run(root, &["why", "Checkout"], false);
        assert!(
            result["error"].as_str().unwrap().contains(expected),
            "{result}"
        );
    }
}
