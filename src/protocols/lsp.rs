use super::{Query, Reply, INVALID_PARAMS, METHOD_NOT_FOUND};
use serde_json::{json, Value};
use std::path::Path;
use vitrifi::{model::Diagnostic, parser, target, workflow};

pub(super) fn initialize() -> Value {
    json!({
        "capabilities":{"textDocumentSync":{"openClose":true,"change":1},"positionEncoding":"utf-16"},
        "serverInfo":{"name":"vitrifi","version":env!("CARGO_PKG_VERSION")}
    })
}

pub(super) fn request(root: &Path, method: &str, params: &Value) -> Reply {
    let path = || params["path"].as_str().ok_or(INVALID_PARAMS);
    let query = match method {
        "vitrifi/map" => Query::Map,
        "vitrifi/contract" => Query::Contract(path()?),
        "vitrifi/impact" => Query::Impact(path()?),
        _ => return Err(METHOD_NOT_FOUND),
    };
    query
        .run(root)
        .map_err(|_| (-32602, "Cannot read workspace report for this path"))
}

pub(super) fn notification(root: &Path, method: &str, params: &Value) -> Option<Value> {
    let doc = &params["textDocument"];
    let uri = doc["uri"].as_str()?;
    let path = uri.split(['?', '#']).next()?;
    if !path.ends_with(".vitrifi") {
        return None;
    }
    let path = path
        .strip_prefix("file://")
        .and_then(|file| Path::new(file).strip_prefix(root).ok())
        .and_then(Path::to_str)
        .unwrap_or(path);
    let source = match method {
        "textDocument/didOpen" => Some(doc["text"].as_str()?),
        "textDocument/didChange" => {
            let change = params["contentChanges"].as_array()?.last()?;
            if change.get("range").is_some() {
                return None;
            }
            Some(change["text"].as_str()?)
        }
        "textDocument/didClose" => None,
        _ => return None,
    };
    let diagnostics = source
        .map(|text| diagnostics(path, text))
        .unwrap_or_default();
    let mut result = json!({"uri":uri,"diagnostics":diagnostics});
    if doc["version"].is_i64() {
        result["version"] = doc["version"].clone();
    }
    Some(json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":result}))
}

fn diagnostics(path: &str, text: &str) -> Vec<Value> {
    // Parsers copy the path into each token. Never use an arbitrary URI as a filename.
    let errors = if path.ends_with(".target.vitrifi") {
        target::parse("buffer.target.vitrifi", text).err()
    } else if path.ends_with(".workflow.vitrifi") {
        workflow::parse("buffer.workflow.vitrifi", text).err()
    } else if path.ends_with(".decision.vitrifi") {
        crate::decisions::parse(path, text)
            .err()
            .map(|error| vec![error])
    } else {
        parser::parse("buffer.vitrifi", text).err()
    };
    errors
        .unwrap_or_default()
        .into_iter()
        .map(|d| diagnostic(text, d))
        .collect()
}

fn diagnostic(text: &str, d: Diagnostic) -> Value {
    let line = d.location.line.saturating_sub(1);
    let mut chars = text
        .split('\n')
        .nth(line)
        .unwrap_or_default()
        .trim_end_matches('\r')
        .chars();
    let start: usize = chars
        .by_ref()
        .take(d.location.column.saturating_sub(1))
        .map(char::len_utf16)
        .sum();
    let end = start + chars.next().map_or(0, char::len_utf16);
    json!({"range":{"start":{"line":line,"character":start},"end":{"line":line,"character":end}},
        "severity":1,"code":d.code,"message":d.message,"source":"vitrifi"})
}
