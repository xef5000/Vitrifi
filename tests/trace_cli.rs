use serde_json::{json, Value};
use std::{fs, process::Command};

const SAMPLE: &str = include_str!("../examples/runtime-trace/sample.trace.json");
const TARGET: &str = include_str!("../examples/runtime-trace/Checkout.target.vitrifi");

fn check(trace: &Value, target: &str, expected: i32) -> Value {
    let root = tempfile::tempdir_in(".").unwrap();
    fs::write(root.path().join("events.json"), trace.to_string()).unwrap();
    fs::write(root.path().join("App.target.vitrifi"), target).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .current_dir(root.path())
        .args([
            "trace",
            "events.json",
            "--target",
            "App.target.vitrifi",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!root.path().join(".vitrifi").exists());
    assert_eq!(output.status.code(), Some(expected), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn checks_only_supplied_observations_without_host_or_evidence() {
    let mut trace: Value = serde_json::from_str(SAMPLE).unwrap();
    let report = check(&trace, TARGET, 0);
    assert_eq!(report["status"], "observed");
    assert_eq!(report["trusted"], false);
    trace["invocations"][1]["outcome"] = json!("error");
    assert_eq!(check(&trace, TARGET, 1)["status"], "incomplete");
    trace["invocations"][1]["outcome"] = json!("rejection");
    trace["invocations"][1]["complete"] = json!(false);
    assert_eq!(check(&trace, TARGET, 1)["status"], "incomplete");
    trace["invocations"][1]["effects"] = trace["invocations"][0]["effects"].clone();
    let report = check(&trace, TARGET, 1);
    assert_eq!(report["status"], "failed");
    assert!(report["violations"][0]
        .as_str()
        .unwrap()
        .contains("no_effect_on_rejection"));
    assert!(!report["gaps"].as_array().unwrap().is_empty());
}

#[test]
fn checks_java_effect_bounds_and_error_policy_without_analyzer() {
    let target = r#"target feature Checkout {
      purpose "No writes on error";
      cover java "example.App";
      resource Orders table "orders";
      boundary App java ["example.App"];
      operation submit() -> "void" {
        bind java "example.App.submit()";
        effects [write Orders]; dependencies [];
        forbid [read Orders]; no_effect_on_error [write Orders];
      }
    }"#;
    let mut trace: Value = serde_json::from_str(SAMPLE).unwrap();
    trace["invocations"][0]["effects"][0]["action"] = json!("write");
    trace["invocations"][1]["outcome"] = json!("error");
    assert_eq!(check(&trace, target, 0)["status"], "observed");
    trace["invocations"][1]["effects"] = json!([
        {"action":"write","resource":"Orders"},
        {"action":"read","resource":"Orders"},
        {"action":"write","resource":"Customers"}
    ]);
    let report = check(&trace, target, 1);
    let violations = report["violations"].as_array().unwrap();
    assert_eq!(violations.len(), 3);
    assert!(violations[0]
        .as_str()
        .unwrap()
        .contains("no_effect_on_error"));
    assert!(violations[1].as_str().unwrap().contains("forbid"));
    assert!(violations[2].as_str().unwrap().contains("Customers"));
}

#[test]
fn rejects_unrelated_or_malformed_captures() {
    let mut trace: Value = serde_json::from_str(SAMPLE).unwrap();
    trace["invocations"][1]["feature"] = json!("Other");
    assert_eq!(check(&trace, TARGET, 1)["status"], "failed");
    trace["invocations"][1]
        .as_object_mut()
        .unwrap()
        .remove("effects");
    assert!(check(&trace, TARGET, 2)["error"]
        .as_str()
        .unwrap()
        .contains("effects"));
    assert!(check(&json!({"version": 2,"invocations":[]}), TARGET, 2)["error"].is_string());
}
