use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn exchange(root: &Path, requests: &[(&str, Value)]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .args(["mcp", "--root"])
        .arg(root)
        .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25"}})).unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    for (index, (method, params)) in requests.iter().enumerate() {
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","id":index+1,"method":method,"params":params})
        )
        .unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), requests.len() + 1);
    for (id, reply) in replies.iter().enumerate() {
        assert_eq!(reply["id"], id);
    }
    replies
}

fn call(name: &str, args: Value) -> (&'static str, Value) {
    ("tools/call", json!({"name":name,"arguments":args}))
}

fn report(reply: &Value) -> Value {
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn selected_views_preserve_assurance_and_dont_execute_checks() {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let root = dir.path();
    fs::write(
        root.join("cart.vitrifi"),
        r#"feature Cart { requirement Stable "Do not mutate."; }"#,
    )
    .unwrap();
    fs::write(
        root.join("orders.vitrifi"),
        r#"feature Orders { requirement Paid "Must pay."; }"#,
    )
    .unwrap();
    let decision = json!({
        "id":"ADR-1", "feature":"Cart", "title":"Read only", "status":"accepted",
        "context":"Retries", "decision":"Avoid writes", "consequences":"Separate commit"
    });
    fs::write(root.join("cart.decision.vitrifi"), decision.to_string()).unwrap();
    let replies = exchange(
        root,
        &[
            call("vitrifi_map", json!({"compact":true,"feature":"Cart"})),
            call("vitrifi_assurance", json!({"feature":"Cart"})),
            call(
                "vitrifi_decisions",
                json!({"feature":"Cart","compact":true}),
            ),
            call("vitrifi_vet", json!({})),
            call("vitrifi_map", json!({"feature":"Unknown"})),
            call("vitrifi_map", json!({"compact":"false"})),
            call("vitrifi_vet", json!({"execute":true})),
            call("vitrifi_diff", json!({"base":"--invalid"})),
            call("vitrifi_diff", json!({})),
        ],
    );
    let map = report(&replies[1]);
    assert_eq!(map["features"].as_array().unwrap().len(), 1);
    assert_eq!(map["features"][0]["name"], "Cart");
    assert!(map["features"][0].get("requirements").is_none());
    let decisions = report(&replies[3]);
    assert_eq!(decisions["decisions"][0]["id"], "ADR-1");
    assert!(decisions["decisions"][0].get("context").is_none());
    assert!(report(&replies[4])["unknowns"].is_array());
    for id in [5, 8] {
        assert_eq!(replies[id]["result"]["isError"], true);
    }
    for id in [6, 7, 9] {
        assert_eq!(replies[id]["error"]["code"], -32602);
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
    let assurance = report(&replies[2]);
    let ladder = assurance["ladder"]
        .as_array()
        .expect("workspace must expose claim ladders");
    assert!(!ladder.is_empty());
    assert!(ladder.iter().all(|row| row["feature"] == "Cart"));
}

#[test]
fn discovers_resources_and_prompts_without_arbitrary_file_reads() {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let replies = exchange(
        dir.path(),
        &[
            ("resources/list", json!({})),
            ("resources/read", json!({"uri":"vitrifi://docs/language"})),
            ("resources/read", json!({"uri":"vitrifi://workspace/map"})),
            (
                "resources/read",
                json!({"uri":"vitrifi://docs/../Cargo.toml"}),
            ),
            ("prompts/list", json!({})),
            (
                "prompts/get",
                json!({"name":"plan_change","arguments":{"path":"cart.py"}}),
            ),
            (
                "prompts/get",
                json!({"name":"review_diff","arguments":{"base":12}}),
            ),
            call("vitrifi_doc", json!({"topic":"language"})),
            call("vitrifi_doc", json!({"topic":"../Cargo.toml"})),
        ],
    );
    for key in ["resources", "prompts", "tools"] {
        assert!(replies[0]["result"]["capabilities"][key].is_object());
    }
    let list = replies[1]["result"]["resources"].as_array().unwrap();
    for id in [2, 3] {
        let item = &replies[id]["result"]["contents"][0];
        assert!(list
            .iter()
            .any(|r| r["uri"] == item["uri"] && r["mimeType"] == item["mimeType"]));
    }
    let page = &replies[2]["result"]["contents"][0]["text"];
    assert_eq!(page, &report(&replies[8])["body"]);
    assert!(page.as_str().unwrap().contains("feature"));
    assert_eq!(replies[4]["error"]["code"], -32002);
    assert!(replies[5]["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["name"] == "plan_change"));
    assert!(replies[6]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap()
        .contains("cart.py"));
    assert_eq!(replies[7]["error"]["code"], -32602);
    assert_eq!(replies[9]["result"]["isError"], true);
}
