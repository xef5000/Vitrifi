use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn root_uri(root: &Path) -> String {
    let root = root.to_str().unwrap();
    let path = if cfg!(windows) {
        format!(
            "/{}",
            root.strip_prefix(r"\\?\")
                .unwrap_or(root)
                .replace('\\', "/")
        )
    } else {
        root.to_string()
    };
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/:-._~".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

fn session(root: &Path, messages: Vec<Value>) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .args(["lsp", "--root"])
        .arg(root)
        .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for message in [json!({"id":0,"method":"initialize"})]
        .into_iter()
        .chain(messages)
        .chain([
            json!({"id":99,"method":"shutdown"}),
            json!({"method":"exit"}),
        ])
    {
        let mut message = message;
        message["jsonrpc"] = json!("2.0");
        let body = message.to_string();
        write!(input, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let mut rest = std::str::from_utf8(&output.stdout).unwrap();
    let mut results = vec![];
    while !rest.is_empty() {
        let (header, data) = rest.split_once("\r\n\r\n").unwrap();
        let len = header
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse()
            .unwrap();
        let (body, tail) = data.split_at(len);
        let reply: Value = serde_json::from_str(body).unwrap();
        if let Some(id) = reply["id"].as_u64() {
            assert!(reply.get("result").is_some(), "{reply}");
            if id != 99 {
                assert_eq!(id as usize, results.len());
                results.push(reply["result"].clone());
            }
        }
        rest = tail;
    }
    results
}

fn open(uri: &str, text: &str) -> Value {
    json!({"method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"text":text,"version":1}}})
}
fn change(uri: &str, text: &str) -> Value {
    json!({"method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":text}]}})
}
fn request(id: usize, method: &str, uri: &str, line: usize, character: usize) -> Value {
    json!({"id":id,"method":format!("textDocument/{method}"),"params":{"textDocument":{"uri":uri},"position":{"line":line,"character":character}}})
}

#[test]
fn open_contract_host_and_decision_override_disk_in_utf16() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let uri = root_uri(&root);
    let contract = format!("{uri}/my%20cart.vitrifi");
    let host = format!("{uri}/my%20cart.ts");
    let decision = format!("{uri}/cart.decision.vitrifi");
    let disk = "function other() {}";
    fs::write(root.join("my cart.ts"), disk).unwrap();
    let text = r#"feature Cart {
/*😀*/ requirement Paid "Only paid carts";
operation submit() -> String {
  purpose "Place an order";
  bind typescript "my cart.ts" symbol "send";
  requires [/*😀*/Paid];
}
}"#;
    let adr = json!({"id":"cart","status":"accepted","feature":"Cart","title":"Payment","why":"Unsaved rationale","decision":"Require payment","consequences":"Extra step"});
    let r = session(
        &root,
        vec![
            open(&contract, "feature Empty {}"),
            change(&contract, text),
            open(&decision, &adr.to_string()),
            open(&host, "\r\n/*🛒*/ function send() {}"),
            request(1, "hover", &contract, 2, 11),
            request(2, "definition", &contract, 4, 40),
            request(3, "definition", &contract, 5, 18),
            request(4, "hover", &contract, 5, 18),
            request(5, "hover", &contract, 5, 15),
            request(6, "definition", &contract, 2, 12),
            json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":host}}}),
            request(7, "definition", &contract, 2, 12),
            request(8, "hover", &decision, 0, 3),
            json!({"method":"textDocument/didClose","params":{"textDocument":{"uri":contract}}}),
            request(9, "hover", &contract, 2, 11),
        ],
    );
    assert_eq!(r[0]["capabilities"]["hoverProvider"], true);
    assert_eq!(r[0]["capabilities"]["definitionProvider"], true);
    let hover = r[1]["contents"]["value"].as_str().unwrap();
    assert!(
        hover.contains("Place an order")
            && hover.contains("Why: Unsaved rationale")
            && hover.contains("my cart.ts::send")
    );
    assert_eq!(
        r[2],
        json!({"uri":host,"range":{"start":{"line":1,"character":16},"end":{"line":1,"character":20}}})
    );
    assert_eq!(
        r[3],
        json!({"uri":contract,"range":{"start":{"line":1,"character":19},"end":{"line":1,"character":23}}})
    );
    assert_eq!(r[4]["range"]["start"], json!({"line":5,"character":18}));
    assert!(r[4]["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Only paid carts"));
    assert!(r[5].is_null());
    assert_eq!(r[6], r[2]);
    assert!(r[7].is_null());
    assert!(r[8]["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("Require payment"));
    assert!(r[9].is_null());
    assert_eq!(fs::read_to_string(root.join("my cart.ts")).unwrap(), disk);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn native_target_requires_an_exact_unique_covered_binding() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let uri = root_uri(&root);
    let spec = format!("{uri}/orders.target.vitrifi");
    let host = format!("{uri}/orders.py");
    fs::write(
        root.join("orders.py"),
        "class Orders:\n    def get(self): pass\n",
    )
    .unwrap();
    let text = r#"target feature Orders {
  purpose "Show orders";
  cover python "orders.py"; boundary App python ["orders.py"];
  resource Rows table "rows";
  operation preview() -> "?" {
    bind python "orders.py::Orders.get";
    dependencies [];
    effects [db.read Rows];
  }
}"#;
    let definition = |id| request(id, "definition", &spec, 5, 26);
    let r = session(
        &root,
        vec![
            open(&spec, text),
            definition(1),
            request(2, "definition", &spec, 7, 22),
            open(
                &host,
                "class Orders:\n    def get(self): pass\n    def get(self): pass\n",
            ),
            definition(3),
            change(&spec, &text.replace("orders.py", "../orders.py")),
            definition(4),
            change(
                &spec,
                &text.replace("cover python \"orders.py\"", "cover python \"other.py\""),
            ),
            definition(5),
            request(
                6,
                "hover",
                &format!("{uri}/%2e%2e/orders.target.vitrifi"),
                0,
                15,
            ),
            request(7, "hover", &spec, 1, 12),
        ],
    );
    assert_eq!(
        r[1],
        json!({"uri":host,"range":{"start":{"line":1,"character":8},"end":{"line":1,"character":11}}})
    );
    assert_eq!(r[2]["range"]["start"], json!({"line":3,"character":11}));
    assert!(r[3..].iter().all(Value::is_null), "{r:?}");
}

#[test]
fn imported_references_need_a_unique_export_of_the_correct_kind() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let uri = root_uri(&root);
    let module = format!("{uri}/app.vitrifi");
    let other = format!("{uri}/shared.vitrifi");
    let source = "use \"shared.vitrifi\" as S; feature App { check Test { run [\"Paid\"]; covers [S.Paid]; } }";
    let definition = |id| request(id, "definition", &module, 0, source.rfind("Paid").unwrap());
    let r = session(
        &root,
        vec![
            open(&module, source),
            open(
                &other,
                "feature Shared { export requirement Paid \"Paid\"; }",
            ),
            definition(1),
            request(2, "definition", &module, 0, source.find("Paid").unwrap()),
            change(&other, "feature Shared { requirement Paid \"Paid\"; }"),
            definition(3),
            change(&other, "feature Shared { export type Paid; }"),
            definition(4),
            change(
                &other,
                "feature Shared { export requirement Paid \"Paid\"; type Paid; }",
            ),
            definition(5),
        ],
    );
    assert_eq!(r[1]["uri"], other);
    assert!(r[2..].iter().all(Value::is_null));
}

#[cfg(unix)]
#[test]
fn traversal_and_symlinks_never_jump_outside_the_workspace() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let root = fixture.path().canonicalize().unwrap().join("project");
    fs::create_dir(&root).unwrap();
    let outside = root.parent().unwrap().join("host.py");
    let host = "def send(): pass";
    fs::write(&outside, host).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link.py")).unwrap();
    let uri = root_uri(&root);
    let spec = format!("{uri}/send.vitrifi");
    let text =
        r#"feature Mail { operation send() -> String { bind python "link.py" symbol "send"; } }"#;
    let r = session(
        &root,
        vec![
            open(&spec, text),
            open(&format!("{uri}/link.py"), host),
            request(1, "definition", &spec, 0, 26),
            change(&spec, &text.replace("link.py", "../host.py")),
            request(2, "definition", &spec, 0, 26),
            open(&format!("{uri}/%2e%2e/send.vitrifi"), text),
            request(3, "hover", &format!("{uri}/%2e%2e/send.vitrifi"), 0, 26),
        ],
    );
    assert!(r[1..].iter().all(Value::is_null));
}
