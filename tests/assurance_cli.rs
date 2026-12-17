use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn cli(root: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .args(args)
        .args(["--root", root.to_str().unwrap(), "--json"])
        .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
        .env("VITRIFI_JAVA", "do-not-execute-java")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}
fn row<'a>(view: &'a Value, kind: &str) -> &'a Value {
    view["ladder"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == kind)
        .unwrap()
}
const SPEC: &str = r#"target feature Shop {
  purpose "Preview only";
  cover python "app.py";
  boundary App python ["app.py"];
  resource Orders table "orders";
  operation preview() -> "?" {
    bind python "app.py::preview";
    effects [db.read Orders]; dependencies []; forbid [write Orders];
  }
}"#;
const SOURCE: &str = "def preview():\n    db.execute('SELECT * FROM orders')\n";

#[test]
fn independent_snapshots_and_conformance_are_scoped_to_current_inputs() {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = dir.path();
    let target = root.join("Shop.target.vitrifi");
    let source = root.join("app.py");
    fs::write(&target, SPEC).unwrap();
    fs::write(&source, SOURCE).unwrap();
    let view = || cli(root, &["assurance"], 0);
    let level = || row(&view(), "operation_effects")["level"].clone();
    assert_eq!(level(), "declared");
    cli(root, &["generate"], 0);
    assert_eq!(level(), "derived");
    assert_eq!(row(&view(), "policy:forbid")["level"], "declared");
    cli(root, &["check"], 0);
    assert!(!root.join(".vitrifi/conformance.json").exists());
    fs::write(&source, format!("{SOURCE}# same generated text\n")).unwrap();
    assert_eq!(level(), "declared");
    cli(root, &["generate"], 0);
    assert_eq!(level(), "derived");
    cli(root, &["conform"], 0);
    let contract = cli(root, &["contract", "app.py"], 0);
    for kind in [
        "operation_effects",
        "boundary_dependencies",
        "public_api_coverage",
        "policy:forbid",
    ] {
        assert_eq!(
            row(&contract, kind)["level"],
            "conformed",
            "{kind}: {contract}"
        );
    }
    let record = root.join(".vitrifi/conformance.json");
    let old = fs::read(&record).unwrap();
    let mut tampered: Value = serde_json::from_slice(&old).unwrap();
    tampered["conformance"]["policy_results"][0]["binding"] = json!("app.py::other");
    fs::write(&record, tampered.to_string()).unwrap();
    assert_eq!(level(), "derived");
    assert_eq!(row(&view(), "policy:forbid")["level"], "declared");
    fs::write(record, old).unwrap();
    fs::write(&target, format!("{SPEC}\n")).unwrap();
    assert_eq!(level(), "declared");
    fs::write(source, SOURCE.replace("SELECT * FROM", "DELETE FROM")).unwrap();
    cli(root, &["conform"], 1);
    let failed = view();
    assert_eq!(row(&failed, "policy:forbid")["status"], "violated");
    assert_eq!(row(&failed, "operation_effects")["status"], "violated");
    fs::remove_file(target).unwrap();
    assert_eq!(view()["ladder"], json!([]));
}

#[test]
fn requirements_keep_legacy_check_links_and_do_not_trust_unlinked_success() {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = dir.path();
    fs::write(
        root.join("policy.vitrifi"),
        r#"feature Policy {
        requirement Good "exercised"; requirement Missing "unchecked";
        check Happy { run ["true"]; covers [Good]; }
    }"#,
    )
    .unwrap();
    cli(root, &["verify"], 0);
    let view = cli(root, &["assurance"], 0);
    assert_eq!(view["claims"][0]["checks"], view["ladder"][0]["checks"]);
    assert_eq!(view["ladder"][0]["level"], "executed");
    assert_eq!(view["ladder"][1]["level"], "declared");
    fs::write(root.join("input.txt"), "changed").unwrap();
    let stale = cli(root, &["assurance"], 0);
    assert_eq!(stale["ladder"][0]["status"], "stale");
    assert_eq!(stale["ladder"][0]["level"], "declared");
}

#[test]
fn unsigned_certificate_and_trace_are_not_proof_or_execution() {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = dir.path();
    let base = Path::new("examples/workflow-checkout/src/main/java/dev/vitrifi/example/checkout");
    let workflow = "Checkout.Discounts.workflow.vitrifi";
    for path in [workflow, "Checkout.Discounts.target.vitrifi"] {
        fs::copy(base.join(path), root.join(path)).unwrap();
    }
    let fake = json!({"workflow":workflow,"status":"passed","fresh":true,"complete":true,"level":"proved"});
    fs::write(root.join("test.proof.json"), fake.to_string()).unwrap();
    fs::create_dir(root.join(".vitrifi")).unwrap();
    fs::write(root.join(".vitrifi/java-evidence.json"), fake.to_string()).unwrap();
    let view = cli(root, &["assurance"], 0);
    assert_eq!(
        row(&view, "workflow_equivalence")["next"],
        "vitrifi workflow proof-check test.proof.json --record"
    );
    assert!(row(&view, "workflow_equivalence")["provenance"]
        .as_str()
        .unwrap()
        .contains("unchecked"));
    assert!(view["ladder"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["level"] == "declared"));
}

#[cfg(unix)]
#[test]
fn java_execution_requires_the_right_path_receipt_and_unchanged_dependencies() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src/main/java")).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("target/analyzer.jar"), "fixture").unwrap();
    fs::write(root.join("target/library.jar"), "library").unwrap();
    fs::write(root.join("target/classpath.txt"), "target/library.jar").unwrap();
    fs::write(
        root.join("src/main/java/App.java"),
        "package example; class App { public int apply() { return 1; } }",
    )
    .unwrap();
    fs::write(
        root.join("App.target.vitrifi"),
        r#"target feature Example {
        purpose "No writes on error"; cover java "example.App";
        resource Orders table "orders"; boundary App java ["example.App"];
        operation apply() -> "int" { bind java "example.App.apply()";
            effects [write Orders]; dependencies []; no_effect_on_error [write Orders]; }
    }"#,
    )
    .unwrap();
    let model = json!({"diagnostics":[],"operations":[{
        "id":"src/main/java/App.java::example.App.apply()","path":"src/main/java/App.java",
        "symbol":"example.App.apply()","language":"java","line":1,"signature":"int example.App.apply()",
        "parameters":[],"returns":"int","feature":{"name":"Example","purpose":"No writes on error"},
        "calls":[],"direct_effects":[],"policies":[{"kind":"no_effect_on_error","effect":{"action":"write","resource":"Orders"}}]
    }],"inventory":{"version":2,"classes":[{"name":"example.App","path":"src/main/java/App.java","public_methods":["example.App.apply()"],"unsupported_api":[]}],
        "resources":[{"owner":"example.App","path":"src/main/java/App.java","table":"orders","resource":"Orders"}]}});
    let adapter = root.join("target/java");
    fs::write(&adapter, format!("#!/bin/sh\nprintf '%s' '{model}'\n")).unwrap();
    fs::set_permissions(&adapter, fs::Permissions::from_mode(0o755)).unwrap();
    let policy = json!({"feature":"Example","method":"example.App.apply()","kind":"no_effect_on_error","action":"write","resource":"Orders","status":"passed"});
    let report = json!({"schema_version":1,"session_id":"$VITRIFI_SESSION_ID","complete":true,"status":"passed","scenarios":[{"name":"invalid","outcome":"passed"}],"invocations":[{"feature":"Example","method":"example.App.apply()","scenario":"invalid","outcome":"$1","events":[],"policies":[policy]}],"violations":[],"gaps":[],"policy_coverage":[policy]});
    fs::write(
        root.join("runner.sh"),
        format!("cat > \"$VITRIFI_TRACE_FILE\" <<EOF\n{report}\nEOF\n"),
    )
    .unwrap();
    let run = |args: &[&str], success: bool| {
        let result = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
            .args([
                "--root",
                root.to_str().unwrap(),
                "--json",
                "--java-analyzer",
                "target/analyzer.jar",
                "--classpath-file",
                "target/classpath.txt",
            ])
            .args(args)
            .env("VITRIFI_JAVA", &adapter)
            .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
            .env("TMPDIR", root.join("target"))
            .output()
            .unwrap();
        assert_eq!(result.status.success(), success, "{result:?}");
    };
    let claim = || row(&cli(root, &["assurance"], 0), "policy:no_effect_on_error").clone();
    run(&["conform"], true);
    assert_eq!(claim()["status"], "runtime_required");
    run(&["verify", "--", "sh", "runner.sh", "returned"], false);
    assert_ne!(claim()["level"], "executed");
    run(&["verify", "--", "sh", "runner.sh", "threw"], true);
    assert_eq!(claim()["level"], "executed");
    fs::write(root.join("target/library.jar"), "replacement").unwrap();
    assert_eq!(claim()["level"], "declared");
    fs::write(root.join("target/library.jar"), "library").unwrap();
    let evidence = root.join(".vitrifi/java-evidence.json");
    let mut edited: Value = serde_json::from_slice(&fs::read(&evidence).unwrap()).unwrap();
    edited["runtime"]["invocations"][0]["outcome"] = json!("returned");
    fs::write(evidence, edited.to_string()).unwrap();
    assert_ne!(claim()["level"], "executed");
}

#[test]
fn aggregate_failure_is_not_a_verdict_on_unrelated_operations_or_features() {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = dir.path();
    fs::write(
        root.join("Shop.target.vitrifi"),
        SPEC.replace(
            "  }\n}",
            r#"  }
  operation other() -> "?" {
    bind python "app.py::other"; effects []; dependencies [];
  }
}"#,
        ),
    )
    .unwrap();
    fs::write(
        root.join("app.py"),
        "def preview():\n    db.execute('DELETE FROM orders')\ndef other():\n    pass\n",
    )
    .unwrap();
    fs::write(
        root.join("Billing.target.vitrifi"),
        SPEC.replace("Shop", "Billing")
            .replace("app.py", "billing.py")
            .replace("Orders", "Invoices")
            .replace("orders", "invoices"),
    )
    .unwrap();
    fs::write(
        root.join("billing.py"),
        SOURCE.replace("orders", "invoices"),
    )
    .unwrap();
    cli(root, &["conform"], 1);
    let view = cli(root, &["assurance"], 0);
    let get = |id: &str| {
        view["ladder"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("missing {id}: {}", view["ladder"]))
    };
    assert_eq!(get("Shop::preview#operation_effects")["status"], "violated");
    assert_eq!(get("Shop::other#operation_effects")["status"], "unknown");
    assert_eq!(
        get("Billing::preview#operation_effects")["status"],
        "unknown"
    );
    let policy = get("Billing::preview#policy:forbid[db.write Invoices]");
    assert_eq!(policy["status"], "passed");
    assert_eq!(policy["static_status"], "passed");
    assert_eq!(policy["level"], "declared");
}
