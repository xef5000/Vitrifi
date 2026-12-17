use serde_json::Value;
use std::{fs, path::Path, process::Command};
use vitrifi::{adapters, java, target};

fn run(root: &Path, command: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .args([command, "--json", "--root"])
        .arg(root)
        .env("VITRIFI_JAVA", "not-a-java-runtime")
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    assert_eq!(
        value["status"] == "passed",
        output.status.success(),
        "{value}"
    );
    value
}

#[test]
fn native_inventory_signatures_and_snapshots_without_java() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    for (lang, ext, symbol, ty, source) in [
        (
            "python",
            "py",
            "double",
            "int",
            "def double(x: int) -> int:\n    return x + x\n",
        ),
        (
            "typescript",
            "ts",
            "double",
            "number",
            "export const double = (x: number): number => x + x;",
        ),
        (
            "javascript",
            "js",
            "double",
            "?",
            "export function double(x) { return x + x; }",
        ),
        ("ruby", "rb", "double", "?", "def double(x)\n x + x\nend\n"),
        (
            "go",
            "go",
            "Double",
            "int",
            "package math\nfunc Double(x int) int { return x + x }\n",
        ),
        (
            "rust",
            "rs",
            "double",
            "i32",
            "pub fn double(x:i32) -> i32 {x+x}",
        ),
        ("c", "c", "twice", "int", "int twice(int x) { return x+x; }"),
        (
            "cpp",
            "cpp",
            "twice",
            "int",
            "int twice(int x) { return x+x; }",
        ),
        (
            "csharp",
            "cs",
            "Math.Twice",
            "int",
            "class Math { public static int Twice(int x) { return x+x; } }",
        ),
        (
            "kotlin",
            "kt",
            "double",
            "Int",
            "fun double(x: Int): Int = x + x\n",
        ),
        (
            "php",
            "php",
            "twice",
            "int",
            "<?php function twice(int $x): int { return $x+$x; }",
        ),
    ] {
        fs::write(root.join(format!("math.{ext}")), source).unwrap();
        fs::write(
            root.join(format!("{lang}.target.vitrifi")),
            format!(
                r#"target feature Math_{lang} {{
          purpose "Double a number";
          cover {lang} "math.{ext}";
          boundary Math {lang} ["math.{ext}"];
          operation twice(x: "{ty}") -> "{ty}" {{
            bind {lang} "math.{ext}::{symbol}";
            effects []; dependencies [];
          }}
        }}"#
            ),
        )
        .unwrap();
    }
    for cmd in ["conform", "generate", "check"] {
        let value = run(root, cmd);
        assert_eq!(value["status"], "passed", "{cmd}: {value}");
    }
    fs::remove_file(root.join("Math_rust.vitrifi")).unwrap();
    assert_eq!(run(root, "check")["status"], "stale");
    fs::write(
        root.join("math.py"),
        "def double(x: str) -> str:\n    return x+x\ndef unexpected(): pass\n",
    )
    .unwrap();
    let failed = run(root, "conform");
    for code in ["TARGET_SIGNATURE", "TARGET_UNDECLARED_ENTRY"] {
        assert!(
            failed["conformance"]["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == code),
            "{failed}"
        );
    }
}

const CONTRACT: &str = r#"target feature Shop {
  purpose "Keep the checkout read-only";
  cover python "app.py";
  boundary App python ["app.py"];
  boundary Store python ["store.py"];
  resource Orders table "orders";
  operation preview() -> "?" {
    bind python "app.py::preview";
    effects [db.read Orders]; dependencies [Store]; forbid [write Orders];
  }
}"#;

#[test]
fn calls_propagate_literal_effects_and_unknowns_without_trusting_target_permissions() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    fs::write(
        root.join("app.py"),
        "from store import load\ndef preview():\n    return load()\n",
    )
    .unwrap();
    let contract = target::parse("Shop.target.vitrifi", CONTRACT).unwrap();
    let analyze = |body: &str| {
        fs::write(root.join("store.py"), format!("def load():\n    {body}\n")).unwrap();
        adapters::analyze(
            root,
            std::slice::from_ref(&contract),
            &java::Options {
                analyzer: Default::default(),
                java: Default::default(),
                source_root: Default::default(),
                classpath_file: Default::default(),
            },
        )
        .unwrap()
        .program
    };
    let program = analyze("db.execute('SELECT * FROM orders')");
    let report = target::conform(std::slice::from_ref(&contract), &program);
    assert_eq!(report.status, "passed", "{:?}", report.diagnostics);
    let mut restricted = contract.clone();
    restricted.operations[0].dependencies.clear();
    assert!(target::conform(&[restricted], &program)
        .diagnostics
        .iter()
        .any(|d| d.code == "TARGET_DEPENDENCY_EXCEEDED"));
    let bad = analyze("db.execute('DELETE FROM orders')");
    let report = target::conform(std::slice::from_ref(&contract), &bad);
    assert_eq!(report.status, "failed");
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == "TARGET_FORBIDDEN_EFFECT"));
    assert_eq!(
        report.policy_results[0].effect_path,
        ["app.py::preview", "store.py::load"]
    );
    for body in ["db.execute(sql)", "unknown()"] {
        assert_eq!(
            target::conform(std::slice::from_ref(&contract), &analyze(body)).status,
            "incomplete"
        );
    }
}

#[test]
fn native_lint_rejects_mixed_languages_and_out_of_scope_bindings() {
    for invalid in [
        CONTRACT.replace("bind python", "bind ruby"),
        CONTRACT.replace("app.py::preview", "other.py::preview"),
        CONTRACT.replace("app.py", "../app.py"),
    ] {
        assert!(target::parse("bad.target.vitrifi", &invalid).is_err());
    }
}

#[test]
fn c_struct_return_does_not_hide_an_extra_entry() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("app.c"),"struct Item { int value; };\nint twice(int x) { return x+x; }\nstruct Item make(void) { return (struct Item){0}; }\n").unwrap();
    fs::write(
        root.join("App.target.vitrifi"),
        r#"target feature App {
        purpose "Public math"; cover c "app.c"; boundary App c ["app.c"];
        operation twice(x: "int") -> "int" { bind c "app.c::twice"; effects []; dependencies []; }
    }"#,
    )
    .unwrap();
    let result = run(root, "conform");
    assert!(
        result["conformance"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "TARGET_UNDECLARED_ENTRY"
                && d["message"].as_str().unwrap().contains("make")),
        "{result}"
    );
}

#[test]
fn selected_snapshot_check_does_not_mark_other_targets_obsolete() {
    let result = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .args([
            "check",
            "--root",
            "examples/polyglot",
            "--target",
            "Checkout.target.vitrifi",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(
        value["generated"]["files"],
        serde_json::json!(["Checkout.vitrifi"])
    );
}

#[test]
fn malformed_native_target_does_not_fall_back_to_java() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("bad.target.vitrifi"),
        "target feature Bad { cover python \"app.py\";",
    )
    .unwrap();
    let result = run(dir.path(), "generate");
    assert_eq!(result["diagnostics"][0]["code"], "TARGET_PARSE");
}
