//! Reverse the declared call graph; never infer an executed path from a binding.
use crate::workspace;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
};
use vitrifi::{compiler, effects, host};

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub fn report(root: &Path, entry: &Path) -> Result<Value, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let path = compiler::slash(entry.strip_prefix(&root).unwrap_or(entry));
    if !compiler::repository_files(&root)?.contains(&path) {
        return Err(format!("Not a discovered repository file: {path}"));
    }
    let view = workspace::snapshot(&root, None)?;
    let mut owners = BTreeSet::new();
    let mut direct = BTreeSet::new();
    for owner in rows(&view["ownership"]).filter(|o| o["path"] == path) {
        let name = text(&owner["feature"]);
        owners.insert(name);
        if let Some(op) = text(&owner["via"]).strip_prefix("binding:") {
            direct.insert(format!("{name}::{op}"));
        }
    }
    for feature in rows(&view["features"]).filter(|f| f["path"] == path) {
        owners.insert(text(&feature["name"]));
    }
    // A file may be covered only by a boundary. In that case retain the
    // whole feature as a possible impact rather than silently dropping it.
    let bound: BTreeSet<_> = direct
        .iter()
        .filter_map(|id| id.split_once("::").map(|(f, _)| f.to_owned()))
        .collect();
    let mut broad = BTreeSet::new();
    for feature in rows(&view["features"]) {
        let name = text(&feature["name"]);
        if owners.contains(name) && !bound.contains(name) {
            broad.insert(name);
            for op in rows(&feature["operations"]) {
                direct.insert(format!("{name}::{}", text(&op["name"])));
            }
        }
    }
    let mut callers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for edge in rows(&view["edges"]).filter(|e| e["relation"] == "calls") {
        callers
            .entry(text(&edge["to"]))
            .or_default()
            .insert(text(&edge["from"]));
    }
    let mut queue: VecDeque<_> = direct.iter().map(String::as_str).collect();
    let mut affected: BTreeSet<_> = queue.iter().copied().collect();
    let mut via = BTreeMap::new();
    while let Some(operation) = queue.pop_front() {
        for &caller in callers.get(operation).into_iter().flatten() {
            if affected.insert(caller) {
                via.insert(caller, operation);
                queue.push_back(caller);
            }
        }
    }
    let mut requirements = BTreeSet::new();
    for edge in rows(&view["edges"]) {
        if affected.contains(text(&edge["from"]))
            && matches!(text(&edge["relation"]), "ensures" | "requires")
        {
            requirements.insert(text(&edge["to"]));
        }
    }
    let mut checks = BTreeSet::new();
    let mut uncovered = requirements.clone();
    for edge in rows(&view["edges"]).filter(|e| e["relation"] == "covers") {
        let claim = text(&edge["to"]);
        if requirements.contains(claim) {
            checks.insert(text(&edge["from"]));
            uncovered.remove(claim);
        }
    }
    let language = host::language_for(&path);
    let sites = match language {
        Some(
            lang @ ("python" | "javascript" | "typescript" | "go" | "rust" | "c" | "cpp" | "csharp"
            | "kotlin"),
        ) => Some(effects::analyze(
            if path.to_ascii_lowercase().ends_with(".tsx") {
                "tsx"
            } else {
                lang
            },
            &compiler::read_inside(&root, &path)?,
        )),
        _ => None,
    };
    Ok(
        json!({"schema":"vitrifi.impact/1","path":path,"owners":owners,"feature_wide":broad,"direct":direct,"affected":affected,"via":via,"requirements":requirements,"checks":checks,"uncovered":uncovered,"candidate_effects":sites,"workspace_status":view["status"],"diagnostics":view["diagnostics"],"scope":"Declared callers and linked checks only. Feature-wide matches are conservative. Candidate effects are syntax, not execution; null means unsupported. No checks ran. An empty set is not proof of isolation."}),
    )
}

pub fn run(root: &Path, entry: Option<&Path>, json: bool) -> Result<u8, String> {
    let result = report(root, entry.ok_or("impact requires a repository file")?)?;
    if json {
        println!("{result}");
    } else {
        println!(
            "Impact of {} (workspace: {})",
            text(&result["path"]),
            text(&result["workspace_status"])
        );
        for key in [
            "owners",
            "feature_wide",
            "affected",
            "requirements",
            "checks",
            "uncovered",
        ] {
            let values = rows(&result[key]).map(text).collect::<Vec<_>>();
            println!(
                "{key}: {}",
                if values.is_empty() {
                    "none identified".into()
                } else {
                    values.join(", ")
                }
            );
        }
        for site in rows(&result["candidate_effects"]) {
            println!(
                "  line {}: possible {} via {}",
                site["line"],
                text(&site["operation"]),
                text(&site["call"])
            );
        }
        println!("{}", text(&result["scope"]));
    }
    Ok(u8::from(result["workspace_status"] == "failed"))
}
