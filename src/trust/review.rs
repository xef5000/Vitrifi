//! Compare declared authority, not implementation reachability. Keep all applicable
//! severities: widening must not hide a simultaneous signature break or vice versa.
use serde_json::{json, Value};

pub const LEVELS: [&str; 4] = ["widening", "breaking", "narrowing", "editorial"];

fn body(item: &Value) -> &Value {
    // Workflow operations have a statement array named `body`, not a feature wrapper.
    item.get("body").filter(|v| v.is_object()).unwrap_or(item)
}

fn set_delta(hints: &mut Vec<Value>, field: &str, old: &Value, new: &Value, permission: bool) {
    for (items, other, added) in [(new, old, true), (old, new, false)] {
        let change = match (permission, added) {
            (true, true) => "granted",
            (false, true) => "added",
            (_, false) => "removed",
        };
        let severity = if added == permission {
            "widening"
        } else {
            "narrowing"
        };
        for item in items.as_array().into_iter().flatten() {
            if !other.as_array().is_some_and(|values| values.contains(item)) {
                hints.push(json!({"field":field,"change":change,"value":item,"severity":severity}));
            }
        }
    }
}

pub fn hints(key: &str, before: Option<&Value>, after: Option<&Value>) -> Vec<Value> {
    let mut hints = vec![];
    let old = before.unwrap_or(&Value::Null);
    let new = after.unwrap_or(&Value::Null);
    let modified = before.is_some() && after.is_some();
    if key == "decision" || key == "purpose" || key == "questions" {
        return hints;
    }
    if key == "covers" || key == "imports" {
        set_delta(&mut hints, key, old, new, key == "imports");
        return hints;
    }
    if old["public"] != new["public"] {
        if new["public"] == true {
            hints.push(json!({"field":"public","change":"granted","severity":"widening"}));
        } else if old["public"] == true {
            hints.push(json!({"field":"public","change":"removed","severity":"breaking"}));
        }
    }
    let (old, new) = (body(old), body(new));
    for field in ["effects", "dependencies", "allows", "calls", "classes"] {
        set_delta(&mut hints, field, &old[field], &new[field], true);
    }
    for field in [
        "policies",
        "ensures",
        "requires",
        "no_effect_on_rejection",
        "covers",
        "paths",
    ] {
        set_delta(&mut hints, field, &old[field], &new[field], false);
    }
    let kind = key.split_whitespace().next().unwrap_or_default();
    if after.is_none() {
        if matches!(
            kind,
            "operation" | "leaf" | "boundary" | "requirement" | "check"
        ) {
            hints.push(json!({"field":kind,"change":"coverage_removed","severity":"widening"}));
        }
        if matches!(
            kind,
            "operation" | "leaf" | "resource" | "type" | "name" | "feature"
        ) {
            hints.push(json!({"field":kind,"change":"removed","severity":"breaking"}));
        }
    }
    if new["kind"] == "check" && (old["command"] != new["command"] || old["cwd"] != new["cwd"]) {
        hints.push(json!({"field":"check","change":"execution_changed","severity":"widening"}));
    }
    if modified {
        for field in ["parameters", "returns", "binding", "table", "kind"] {
            if old[field] != new[field] {
                hints.push(json!({"field":field,"change":"modified","severity":"breaking"}));
            }
        }
        // Replacing a binding, requirement, or executable guard can remove an
        // existing restriction without changing a single named permission.
        for field in ["binding", "table", "kind", "text", "body"] {
            if old[field] != new[field] {
                hints.push(json!({"field":field,"change":"replaced","severity":"widening"}));
            }
        }
        if old["timeout"] != new["timeout"] {
            let severity = if new["timeout"].as_u64() > old["timeout"].as_u64() {
                "widening"
            } else {
                "narrowing"
            };
            hints.push(json!({"field":"timeout","change":"modified","severity":severity}));
        }
        if matches!(kind, "name" | "feature" | "language" | "emit" | "actions") {
            hints.push(json!({"field":kind,"change":"modified","severity":"breaking"}));
            if matches!(kind, "language" | "emit" | "actions") {
                hints.push(json!({"field":kind,"change":"replaced","severity":"widening"}));
            }
        }
    }
    hints
}
