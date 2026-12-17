use super::{Query, Reply, INVALID_PARAMS, METHOD_NOT_FOUND};
use serde_json::{json, Value};
use std::path::Path;

mod catalog;
mod view;

pub(super) fn initialize(params: &Value) -> Value {
    let version = params["protocolVersion"]
        .as_str()
        .filter(|v| ["2024-11-05", "2025-03-26", "2025-06-18"].contains(v))
        .unwrap_or("2025-11-25");
    json!({
        "protocolVersion":version,
        "capabilities":{"tools":{},"resources":{},"prompts":{}},
        "serverInfo":{"name":"vitrifi","version":env!("CARGO_PKG_VERSION")}
    })
}

struct Tool {
    name: &'static str,
    description: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
}

const VIEW: &[&str] = &["feature", "compact"];
const TOOLS: &[Tool] = &[
    Tool {
        name: "vitrifi_map",
        description: "Read architecture and ownership. Select an exact feature or request compact summaries.",
        required: &[],
        optional: VIEW,
    },
    Tool {
        name: "vitrifi_contract",
        description: "Read the architecture contract for a repository-relative file.",
        required: &["path"],
        optional: VIEW,
    },
    Tool {
        name: "vitrifi_impact",
        description: "Find affected operations, requirements, checks and candidate effects for a repository-relative file.",
        required: &["path"],
        optional: &[],
    },
    Tool {
        name: "vitrifi_assurance",
        description: "Read claim ladders, evidence and limits without running checks.",
        required: &[],
        optional: VIEW,
    },
    Tool {
        name: "vitrifi_decisions",
        description: "Read validated decisions, optionally by exact feature or decision ID.",
        required: &[],
        optional: &["feature", "id", "compact"],
    },
    Tool {
        name: "vitrifi_diff",
        description: "Compare authored architecture with the merge base of a local Git revision.",
        required: &["base"],
        optional: &[],
    },
    Tool {
        name: "vitrifi_doc",
        description: "List embedded documentation topics or read one topic by name.",
        required: &[],
        optional: &["topic"],
    },
    Tool {
        name: "vitrifi_vet",
        description: "Read diagnostics, risks, unknowns and limits, without executing project commands.",
        required: &[],
        optional: VIEW,
    },
];

impl Tool {
    fn schema(&self) -> Value {
        let mut properties = json!({});
        for &key in self.required.iter().chain(self.optional) {
            properties[key] = if key == "compact" {
                json!({"type":"boolean"})
            } else {
                json!({"type":"string","minLength":1})
            };
        }
        json!({
            "name":self.name, "description":self.description,
            "inputSchema":{"type":"object","properties":properties,"required":self.required,"additionalProperties":false},
            "annotations":{"readOnlyHint":true,"openWorldHint":false}
        })
    }

    fn accepts(&self, args: &Value) -> bool {
        args.as_object().is_some_and(|map| {
            self.required.iter().all(|&key| map.contains_key(key))
                && map.iter().all(|(key, value)| {
                    (self.required.contains(&key.as_str()) || self.optional.contains(&key.as_str()))
                        && if key == "compact" {
                            value.is_boolean()
                        } else {
                            value.as_str().is_some_and(|s| !s.trim().is_empty())
                        }
                })
        })
    }
}

fn run(root: &Path, name: &str, args: &Value) -> Result<Value, String> {
    let text = |key: &str| args[key].as_str();
    let compact = args["compact"] == true;
    let feature = text("feature");
    match name {
        "vitrifi_impact" => Query::Impact(text("path").unwrap()).run(root),
        "vitrifi_diff" => crate::trust::diff(root, text("base").unwrap()),
        "vitrifi_doc" => match text("topic") {
            Some(topic) => catalog::page(topic)
                .map(|body| json!({"topic":topic,"body":body}))
                .ok_or_else(|| format!("Unknown topic: {topic}")),
            None => Ok(
                json!({"topics":crate::topics().iter().map(|(topic,_)| topic).collect::<Vec<_>>()}),
            ),
        },
        "vitrifi_decisions" => {
            let mut records = crate::decisions::list(root)?;
            let rows = records.as_array_mut().ok_or("Invalid decisions report")?;
            rows.retain(|row| {
                feature.is_none_or(|f| row["feature"] == f)
                    && text("id").is_none_or(|id| row["id"] == id)
            });
            if compact {
                for row in rows {
                    keep(row, &["path", "id", "title", "feature", "status"]);
                }
            }
            Ok(json!({"status":"passed", "decisions":records}))
        }
        "vitrifi_map" | "vitrifi_contract" | "vitrifi_vet" | "vitrifi_assurance" => {
            let query = text("path").map_or(Query::Map, Query::Contract);
            let mut view = query.run(root)?;
            if let Some(feature) = feature {
                view::select(&mut view, feature)?;
            }
            if compact || matches!(name, "vitrifi_vet" | "vitrifi_assurance") {
                view::project(&mut view, name, compact);
            }
            Ok(view)
        }
        _ => Err("Unknown workspace tool".into()),
    }
}

fn keep(value: &mut Value, fields: &[&str]) {
    if let Some(object) = value.as_object_mut() {
        object.retain(|key, _| fields.contains(&key.as_str()));
    }
}

pub(super) fn request(root: &Path, method: &str, params: &Value) -> Reply {
    match method {
        "tools/list" => Ok(json!({"tools":TOOLS.iter().map(Tool::schema).collect::<Vec<_>>()})),
        "tools/call" => {
            let empty = json!({});
            let args = params.get("arguments").unwrap_or(&empty);
            let tool = TOOLS
                .iter()
                .find(|tool| params["name"] == tool.name && tool.accepts(args))
                .ok_or(INVALID_PARAMS)?;
            let (text, failed) = match run(root, tool.name, args) {
                Ok(data) => (data.to_string(), false),
                Err(message) => (message, true),
            };
            Ok(json!({"content":[{"type":"text","text":text}],"isError":failed}))
        }
        "resources/list" => Ok(catalog::resources()),
        "resources/read" => catalog::read(root, params),
        "prompts/list" => Ok(catalog::prompts()),
        "prompts/get" => catalog::prompt(params),
        _ => Err(METHOD_NOT_FOUND),
    }
}
