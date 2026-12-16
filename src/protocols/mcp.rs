use super::{Query, Reply, INVALID_PARAMS, METHOD_NOT_FOUND};
use serde_json::{json, Value};
use std::path::Path;

pub(super) fn initialize(params: &Value) -> Value {
    let version = params["protocolVersion"]
        .as_str()
        .filter(|v| ["2024-11-05", "2025-03-26", "2025-06-18"].contains(v))
        .unwrap_or("2025-11-25");
    json!({
        "protocolVersion":version,
        "capabilities":{"tools":{}},
        "serverInfo":{"name":"vitrifi","version":env!("CARGO_PKG_VERSION")}
    })
}

fn file_tool(name: &str, description: &str) -> Value {
    json!({
        "name":name,
        "description":description,
        "inputSchema":{"type":"object","properties":{"path":{"type":"string","minLength":1}},"required":["path"],"additionalProperties":false},
        "annotations":{"readOnlyHint":true,"openWorldHint":false}
    })
}

pub(super) fn request(root: &Path, method: &str, params: &Value) -> Reply {
    match method {
        "tools/list" => Ok(json!({"tools":[
            {
                "name":"vitrifi_map",
                "description":"Read the workspace architecture, ownership, decisions, risks and evidence.",
                "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
                "annotations":{"readOnlyHint":true,"openWorldHint":false}
            },
            file_tool("vitrifi_contract", "Read the architecture contract for one repository-relative source or Vitrifi file."),
            file_tool("vitrifi_impact", "Find affected operations, requirements, recommended checks and candidate effects for one repository-relative file.")
        ]})),
        "tools/call" => {
            let args = match params.get("arguments") {
                Some(Value::Object(map)) => Some(map),
                Some(_) => return Err(INVALID_PARAMS),
                None => None,
            };
            let path = || {
                params["arguments"]["path"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .ok_or(INVALID_PARAMS)
            };
            let query = match (params["name"].as_str(), args.map_or(0, |map| map.len())) {
                (Some("vitrifi_map"), 0) => Query::Map,
                (Some("vitrifi_contract"), 1) => Query::Contract(path()?),
                (Some("vitrifi_impact"), 1) => Query::Impact(path()?),
                _ => return Err(INVALID_PARAMS),
            };
            let (text, failed) = match query.run(root) {
                Ok(data) => (data.to_string(), false),
                Err(message) => (message, true),
            };
            Ok(json!({"content":[{"type":"text","text":text}],"isError":failed}))
        }
        _ => Err(METHOD_NOT_FOUND),
    }
}
