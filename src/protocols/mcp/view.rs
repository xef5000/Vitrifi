use super::{json, keep, Value};
use std::collections::BTreeSet;

// Preserve the original status: filtering rows cannot certify a subset as passing.
pub(super) fn select(view: &mut Value, feature: &str) -> Result<(), String> {
    let features = view["features"]
        .as_array_mut()
        .ok_or("Invalid workspace report")?;
    features.retain(|row| row["name"] == feature);
    if features.is_empty() {
        return Err(format!("No matching feature: {feature}"));
    }
    let mut paths: BTreeSet<_> = features
        .iter()
        .filter_map(|f| f["path"].as_str().map(str::to_owned))
        .collect();
    for key in ["assurance", "claims", "ladder", "ownership", "decisions"] {
        if let Some(rows) = view.get_mut(key).and_then(Value::as_array_mut) {
            rows.retain(|row| row["feature"] == feature);
        }
    }

    paths.extend(
        view["ownership"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| o["path"].as_str().map(str::to_owned)),
    );
    for key in ["diagnostics", "risks", "unknowns"] {
        if let Some(rows) = view.get_mut(key).and_then(Value::as_array_mut) {
            rows.retain(|row| {
                let path = if key == "diagnostics" {
                    &row["location"]["path"]
                } else {
                    &row["path"]
                };
                path == "." || path.as_str().is_some_and(|p| paths.contains(p))
            });
        }
    }
    view["selection"] = json!({"feature":feature,"status_scope":"before feature filtering"});
    if let Some(report) = view.as_object_mut() {
        report.remove("edges");
        report.remove("generated");
    }
    Ok(())
}

pub(super) fn project(view: &mut Value, name: &str, compact: bool) {
    let mut fields = vec![
        "schema",
        "status",
        "selection",
        "entry",
        "features",
        "diagnostics",
        "risks",
        "unknowns",
        "limitations",
    ];
    if name != "vitrifi_vet" {
        fields.extend(["assurance", "evidence"]);
    }
    if name == "vitrifi_assurance" {
        fields.push("ladder");
    }
    if !compact {
        fields.push("claims");
    }
    keep(view, &fields);
    for row in view["features"].as_array_mut().into_iter().flatten() {
        keep(row, &["name", "kind", "path", "purpose"]);
    }
    if compact {
        if let Some(rows) = view.get_mut("ladder").and_then(Value::as_array_mut) {
            for row in rows {
                keep(
                    row,
                    &[
                        "feature", "path", "id", "kind", "level", "status", "limits", "next",
                    ],
                );
            }
        }
    }
}
