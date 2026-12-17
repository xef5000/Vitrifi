use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn exchange(protocol: &str, root: &Path, messages: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .args([protocol, "--root"])
        .arg(root)
        .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for message in messages {
        let body = message.to_string();
        if protocol == "mcp" {
            writeln!(input, "{body}").unwrap();
        } else {
            write!(input, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        }
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    if protocol == "mcp" {
        return stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
    }
    let mut rest = stdout.as_str();
    let mut messages = vec![];
    while !rest.is_empty() {
        let (header, data) = rest.split_once("\r\n\r\n").unwrap();
        let len = header
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse()
            .unwrap();
        let (message, tail) = data.split_at(len);
        messages.push(serde_json::from_str(message).unwrap());
        rest = tail;
    }
    messages
}

#[test]
fn mcp_exposes_only_read_only_workspace_tools() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::write(
        root.join("cart.vitrifi"),
        "feature Cart { export type Receipt; }",
    )
    .unwrap();
    fs::write(root.join("orders.vitrifi"), "feature Orders {}").unwrap();
    let replies = exchange(
        "mcp",
        root,
        &[
            json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"vitrifi_map"}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"vitrifi_contract","arguments":{"path":"cart.vitrifi"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"vitrifi_contract","arguments":{"path":"../cart.vitrifi"}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"verify"}}),
            json!({"jsonrpc":"2.0","id":6,"method":"ping"}),
        ],
    );
    assert_eq!(replies.len(), 7);
    assert_eq!(replies[0]["id"], "init");
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    for name in [
        "map",
        "contract",
        "impact",
        "assurance",
        "decisions",
        "diff",
        "doc",
        "vet",
    ] {
        assert!(
            tools.iter().any(|t| t["name"] == format!("vitrifi_{name}")),
            "{name}"
        );
    }
    assert!(tools
        .iter()
        .all(|t| t["annotations"]["readOnlyHint"] == true));
    for (reply, count) in [(&replies[2], 2), (&replies[3], 1)] {
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{reply}");
        let snapshot: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(snapshot["features"].as_array().unwrap().len(), count);
        assert_eq!(snapshot["features"][0]["name"], "Cart", "{snapshot}");
    }
    assert_eq!(replies[4]["result"]["isError"], true);
    assert_eq!(replies[5]["error"]["code"], -32602);
    assert_eq!(replies[6]["result"], json!({}));
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn lsp_diagnoses_unsaved_full_text_in_utf16_and_clears_errors() {
    let fixture = tempfile::tempdir().unwrap();
    let uri = "file:///cart.vitrifi";
    let replies = exchange(
        "lsp",
        fixture.path(),
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":"feature Cart {\n/*😀*/ @"}}}),
            json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":"feature Cart {}"}]}}),
            json!({"jsonrpc":"2.0","method":"textDocument/didClose","params":{"textDocument":{"uri":uri}}}),
            json!({"jsonrpc":"2.0","id":2,"method":"workspace/executeCommand"}),
            json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
            json!({"jsonrpc":"2.0","method":"exit"}),
        ],
    );
    assert_eq!(replies.len(), 6);
    assert_eq!(
        replies[0]["result"]["capabilities"]["textDocumentSync"]["change"],
        1
    );
    assert_eq!(replies[1]["method"], "textDocument/publishDiagnostics");
    let error = &replies[1]["params"]["diagnostics"][0];
    assert_eq!(error["code"], "LEX_ERROR");
    assert_eq!(error["range"]["start"], json!({"line":1,"character":7}));
    assert_eq!(
        replies[2]["params"],
        json!({"uri":uri,"version":2,"diagnostics":[]})
    );
    assert_eq!(replies[3]["params"], json!({"uri":uri,"diagnostics":[]}));
    assert_eq!(replies[4]["error"]["code"], -32601);
    assert_eq!(replies[5], json!({"jsonrpc":"2.0","id":3,"result":null}));
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 0);
}

#[test]
fn lsp_selects_parsers_by_suffix_and_keeps_queries_on_disk() {
    let fixture = tempfile::tempdir().unwrap();
    fs::write(fixture.path().join("cart.vitrifi"), "feature Saved {}").unwrap();
    let open = |uri: &str| json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"version":1,"text":"@"}}});
    let replies = exchange(
        "lsp",
        fixture.path(),
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize"}),
            open("file:///cart.target.vitrifi"),
            open("file:///cart.workflow.vitrifi"),
            open("file:///cart.decision.vitrifi"),
            open("file:///cart.py"),
            open("file:///cart.vitrifi"),
            json!({"jsonrpc":"2.0","id":2,"method":"vitrifi/contract","params":{"path":"cart.vitrifi"}}),
            json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
            json!({"jsonrpc":"2.0","method":"exit"}),
        ],
    );
    assert_eq!(replies.len(), 7);
    for (reply, code) in replies[1..5].iter().zip([
        "TARGET_PARSE",
        "WORKFLOW_PARSE",
        "INVALID_DECISION",
        "LEX_ERROR",
    ]) {
        assert_eq!(reply["params"]["diagnostics"][0]["code"], code);
    }
    assert_eq!(replies[5]["result"]["features"][0]["name"], "Saved");
}

#[test]
fn impact_reports_match_across_protocols_and_reject_parent_paths() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/checkout");
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize"});
    let path = "domain/discounts.py";
    let mcp = exchange(
        "mcp",
        &root,
        &[
            init.clone(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"vitrifi_impact","arguments":{"path":path}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"vitrifi_impact","arguments":{"path":"../checkout/discounts.vitrifi"}}}),
        ],
    );
    let lsp = exchange(
        "lsp",
        &root,
        &[
            init,
            json!({"jsonrpc":"2.0","id":2,"method":"vitrifi/impact","params":{"path":path}}),
            json!({"jsonrpc":"2.0","id":3,"method":"vitrifi/impact","params":{"path":"../checkout/discounts.vitrifi"}}),
            json!({"jsonrpc":"2.0","id":4,"method":"shutdown"}),
            json!({"jsonrpc":"2.0","method":"exit"}),
        ],
    );
    let report: Value =
        serde_json::from_str(mcp[1]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(report, lsp[1]["result"]);
    assert_eq!(
        report["via"]["Checkout.Discounts::applyDiscount"],
        "Checkout.Discounts::applyCoupon"
    );
    assert_eq!(report["checks"], json!(["Checkout.Discounts::Behavior"]));
    assert_eq!(mcp[2]["result"]["isError"], true);
    assert_eq!(lsp[2]["error"]["code"], -32602);
}
