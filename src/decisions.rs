//! Read-only architecture decisions. No implementation analysis or command execution.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use vitrifi::{compiler, model::Diagnostic};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    #[serde(skip_deserializing)]
    path: String,
    id: String,
    title: String,
    status: String,
    #[serde(alias = "why")]
    context: String,
    decision: String,
    consequences: String,
    feature: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    symbols: Vec<String>,
    #[serde(default)]
    alternatives: Vec<String>,
    #[serde(default)]
    supersedes: Vec<String>,
}

pub fn parse(path: &str, source: &str) -> Result<Decision, Diagnostic> {
    let invalid = |message: String| Diagnostic {
        code: "INVALID_DECISION".into(),
        message,
        location: compiler::location(path),
    };
    if source.trim_start().starts_with('[') {
        return Err(invalid("Expected one decision object, not an array".into()));
    }
    let mut record: Decision = serde_json::from_str(source).map_err(|e| {
        let mut error = invalid(e.to_string());
        error.location.line = e.line().max(1);
        // serde_json reports bytes; Vitrifi locations count Unicode scalars.
        let line = source.lines().nth(error.location.line - 1).unwrap_or("");
        error.location.column = line
            .char_indices()
            .take_while(|(i, _)| *i < e.column())
            .count()
            .max(1);
        error
    })?;
    record.path = path.to_owned();
    if !record.id.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !record
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(invalid(
            "Expected a decision id matching [A-Za-z0-9][A-Za-z0-9_.-]*".into(),
        ));
    }
    if !matches!(
        record.status.as_str(),
        "proposed" | "accepted" | "rejected" | "deprecated" | "superseded"
    ) {
        return Err(invalid(format!(
            "Unknown decision status: {}",
            record.status
        )));
    }
    for (key, value) in [
        ("title", &record.title),
        ("context", &record.context),
        ("decision", &record.decision),
        ("consequences", &record.consequences),
    ] {
        if value.trim().is_empty() {
            return Err(invalid(format!("{key} cannot be blank")));
        }
    }
    if record.feature.as_ref().is_some_and(|f| f.trim().is_empty()) {
        return Err(invalid("feature cannot be blank".into()));
    }
    for file in &mut record.paths {
        if file.trim().is_empty() || file.contains('\\') {
            return Err(invalid(format!("Invalid decision path: {file:?}")));
        }
        *file = compiler::relative_path(path, file).map_err(invalid)?;
    }
    for (key, values) in [
        ("paths", &record.paths),
        ("symbols", &record.symbols),
        ("alternatives", &record.alternatives),
        ("supersedes", &record.supersedes),
    ] {
        let mut seen = BTreeSet::new();
        for item in values {
            if item.trim().is_empty() || !seen.insert(item) {
                return Err(invalid(format!("Blank or duplicate {key} entry: {item:?}")));
            }
        }
    }
    if record.supersedes.contains(&record.id) {
        return Err(invalid("A decision cannot supersede itself".into()));
    }
    if !record.supersedes.is_empty() && matches!(record.status.as_str(), "proposed" | "rejected") {
        return Err(invalid(format!(
            "A {} decision cannot supersede another decision",
            record.status
        )));
    }
    Ok(record)
}

fn validate_history(records: &BTreeMap<String, Decision>) -> Result<(), String> {
    let mut replacements = BTreeMap::new();
    for record in records.values() {
        for id in &record.supersedes {
            let old = records
                .get(id)
                .ok_or_else(|| format!("{}: unknown superseded decision {id}", record.path))?;
            if old.status != "superseded" {
                return Err(format!(
                    "{}: {id} must be marked superseded by {}",
                    old.path, record.id
                ));
            }
            if let Some(other) = replacements.insert(id, &record.id) {
                return Err(format!(
                    "{}: both {other} and {} supersede {id}",
                    record.path, record.id
                ));
            }
        }
    }
    // Follow each replacement chain once, without recursion even for long histories.
    let mut checked = BTreeSet::new();
    for record in records.values() {
        let mut current = record;
        let mut chain = BTreeSet::new();
        while current.status == "superseded" && !checked.contains(&current.id) {
            if !chain.insert(&current.id) {
                return Err(format!(
                    "{}: supersession cycle at {}",
                    current.path, current.id
                ));
            }
            let next = replacements.get(&current.id).ok_or_else(|| {
                format!(
                    "{}: no replacement for superseded decision {}",
                    current.path, current.id
                )
            })?;
            current = &records[*next];
        }
        checked.extend(chain);
    }
    Ok(())
}

fn load(root: &Path) -> Result<Vec<Decision>, String> {
    let files: BTreeSet<_> = compiler::repository_files(root)?.into_iter().collect();
    let mut records = BTreeMap::<String, Decision>::new();
    for path in files.iter().filter(|p| p.ends_with(".decision.vitrifi")) {
        let record = parse(path, &compiler::read_inside(root, path)?).map_err(|e| {
            format!(
                "{path}:{}:{}: {}",
                e.location.line, e.location.column, e.message
            )
        })?;
        if let Some(previous) = records.get(&record.id) {
            return Err(format!(
                "{path}: duplicate decision id {} (also in {})",
                record.id, previous.path
            ));
        }
        for link in &record.paths {
            if !files.contains(link) {
                return Err(format!(
                    "{path}: linked file {link} not found in repository"
                ));
            }
        }
        records.insert(record.id.clone(), record);
    }
    validate_history(&records)?;
    Ok(records.into_values().collect())
}

pub fn list(root: &Path) -> Result<Value, String> {
    serde_json::to_value(load(root)?).map_err(|e| e.to_string())
}

pub fn run(root: &Path, entry: Option<&Path>, json: bool) -> Result<u8, String> {
    let mut records = match load(root) {
        Ok(records) => records,
        Err(error) => {
            if json {
                println!("{}", json!({"status":"failed", "error":error}));
            } else {
                eprintln!("{error}");
            }
            return Ok(1);
        }
    };
    if let Some(entry) = entry {
        let query = entry
            .strip_prefix(root)
            .unwrap_or(entry)
            .to_str()
            .ok_or("Expected a UTF-8 decision query")?;
        let path = query.strip_prefix("./").unwrap_or(query);
        if records.iter().any(|d| d.id == query) {
            records.retain(|d| d.id == query);
        } else {
            records.retain(|d| {
                d.path == path
                    || d.feature.as_deref() == Some(query)
                    || d.paths.iter().any(|p| p == path)
                    || d.symbols.iter().any(|s| s == query)
            });
        }
        if records.is_empty() {
            return Err(format!("No matching architecture decision: {query}"));
        }
    }
    if json {
        println!("{}", json!({"status":"passed", "decisions":records}));
    } else if records.is_empty() {
        println!("No architecture decisions found.");
    } else {
        for d in records {
            println!("{} [{}] {} ({})", d.id, d.status, d.title, d.path);
            if let Some(feature) = d.feature {
                println!("  Feature: {feature}");
            }
            println!(
                "  Why: {}\n  Decision: {}\n  Consequences: {}",
                d.context, d.decision, d.consequences
            );
            for (label, items) in [
                ("Alternatives", d.alternatives),
                ("Paths", d.paths),
                ("Symbols", d.symbols),
                ("Supersedes", d.supersedes),
            ] {
                if !items.is_empty() {
                    println!("  {label}: {}", items.join(", "));
                }
            }
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn json_diagnostics_count_scalars_after_non_ascii_text() {
        let source = "{\n  \"title\": \"🛒\", !}";
        let err = super::parse("cart.decision.vitrifi", source).err().unwrap();
        assert_eq!((err.location.line, err.location.column), (2, 17));
    }
}
