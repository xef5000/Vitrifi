use serde_json::{json, Value};
use std::{fs, process::Command};

const SAMPLE: &str = include_str!("../examples/runtime-trace/sample.trace.json");
const TARGET: &str = include_str!("../examples/runtime-trace/Checkout.target.vitrifi");

fn check(trace: &Value, target: &str, expected: i32) -> Value {
    let root = tempfile::tempdir_in(".").unwrap();
    fs::write(root.path().join("App.target.vitrifi"), target).unwrap();
    replay(root.path(), "App.target.vitrifi", trace, expected)
}

fn replay(root: &std::path::Path, target: &str, trace: &Value, expected: i32) -> Value {
    fs::write(root.join("events.json"), trace.to_string()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .current_dir(root)
        .args(["trace", "events.json", "--target", target, "--json"])
        .output()
        .unwrap();
    assert!(!root.join(".vitrifi").exists());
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

#[test]
fn v2_checks_exact_inputs_and_preserves_failures_across_gaps() {
    let root = tempfile::tempdir_in(".").unwrap();
    let target = "App.target.vitrifi";
    let host = "raise Exception('must not run')";
    fs::write(root.path().join(target), TARGET).unwrap();
    fs::write(root.path().join("host.py"), host).unwrap();
    let replay = |trace: &Value, code| replay(root.path(), target, trace, code);
    let mut trace: Value = serde_json::from_str(SAMPLE).unwrap();
    trace["version"] = json!(2);
    trace["capture"] = json!({
        "state": "complete",
        "targets": [{"path": target, "sha256": vitrifi::compiler::hash_bytes(TARGET.as_bytes())}],
        "sources": [{"path": "host.py", "sha256": vitrifi::compiler::hash_bytes(host.as_bytes())}]
    });
    assert_eq!(replay(&trace, 0)["status"], "observed");
    for field in ["targets", "sources"] {
        let mut missing = trace.clone();
        missing["capture"][field] = json!([]);
        assert_eq!(replay(&missing, 1)["status"], "incomplete");
        let input = &trace["capture"][field][0];
        missing["capture"][field] = json!([input, input]);
        assert!(replay(&missing, 2)["error"].is_string());
    }
    trace["capture"]["state"] = json!("incomplete");
    assert_eq!(replay(&trace, 1)["status"], "incomplete");
    trace["capture"]["state"] = json!("failed");
    assert_eq!(replay(&trace, 1)["status"], "failed");
    trace["capture"]["state"] = json!("complete");
    fs::write(root.path().join("host.py"), "changed").unwrap();
    assert_eq!(replay(&trace, 1)["status"], "stale");
    fs::write(root.path().join(target), format!("{TARGET}\n")).unwrap();
    assert_eq!(replay(&trace, 1)["stale"].as_array().unwrap().len(), 2);
    trace["invocations"][1]["complete"] = json!(false);
    trace["invocations"][1]["effects"] = trace["invocations"][0]["effects"].clone();
    let result = replay(&trace, 1);
    assert_eq!(result["status"], "failed");
    assert_eq!(result["stale"].as_array().unwrap().len(), 2);
    assert!(!result["gaps"].as_array().unwrap().is_empty());
    trace["capture"]["sources"][0]["path"] = json!("../host.py");
    assert!(replay(&trace, 2)["error"].is_string());
}

#[test]
fn replays_real_python_and_node_hosts_with_early_and_late_rejections() {
    let fixtures = std::path::Path::new("examples/runtime-trace/v2");
    for (runtime, host, target) in [
        ("python3", "orders.py", "Orders.target.vitrifi"),
        ("node", "catalog.cjs", "Catalog.target.vitrifi"),
    ] {
        let root = tempfile::tempdir_in(".").unwrap();
        for file in [host, target] {
            fs::copy(fixtures.join(file), root.path().join(file)).unwrap();
        }
        for late in [false, true] {
            let mut command = Command::new(runtime);
            command
                .env("PYTHONDONTWRITEBYTECODE", "1")
                .arg(fixtures.join(host));
            if late {
                command.arg("--late-rejection");
            }
            let output = match command.output() {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    eprintln!("Skipping {host}: {runtime} not installed");
                    break;
                }
                result => result.unwrap(),
            };
            assert!(output.status.success(), "{output:?}");
            let trace = serde_json::from_slice(&output.stdout).unwrap();
            let report = replay(root.path(), target, &trace, i32::from(late));
            assert_eq!(report["trusted"], false);
            if late {
                assert_eq!(report["status"], "failed");
                assert!(report["violations"][0]
                    .as_str()
                    .unwrap()
                    .contains("no_effect_on_rejection"));
            } else {
                assert_eq!(report["status"], "observed");
            }
        }
    }
}
