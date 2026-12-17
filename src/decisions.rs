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
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<Scope>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    assumptions: Vec<Assumption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tradeoffs: Vec<Tradeoff>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    evidence: Vec<Evidence>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    superseded_by: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    feature: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    symbols: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Assumption {
    statement: String,
    revisit_when: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tradeoff {
    benefit: String,
    cost: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    path: String,
    description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchor: Option<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
}

fn normalize_path(module: &str, file: &str) -> Result<String, String> {
    if file.trim().is_empty() || file.contains('\\') {
        return Err(format!("Invalid decision path: {file:?}"));
    }
    compiler::relative_path(module, file)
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
    for file in &mut record.paths {
        *file = normalize_path(path, file).map_err(invalid)?;
    }
    // Keep the flat fields available to workspace and diagnostic consumers.
    if let Some(scope) = &mut record.scope {
        if scope.feature.is_none() && scope.paths.is_empty() && scope.symbols.is_empty() {
            return Err(invalid(
                "scope must specify a feature, paths or symbols".into(),
            ));
        }
        if let Some(feature) = &scope.feature {
            if record.feature.is_some() {
                return Err(invalid(
                    "Specify feature only once, inside or outside scope".into(),
                ));
            }
            record.feature = Some(feature.clone());
        }
        for file in &mut scope.paths {
            *file = normalize_path(path, file).map_err(invalid)?;
        }
        record.paths.extend_from_slice(&scope.paths);
        record.symbols.extend_from_slice(&scope.symbols);
    }
    if record.feature.as_ref().is_some_and(|f| f.trim().is_empty()) {
        return Err(invalid("feature cannot be blank".into()));
    }
    let mut statements = BTreeSet::new();
    for item in &record.assumptions {
        if item.statement.trim().is_empty()
            || item.revisit_when.trim().is_empty()
            || !statements.insert(&item.statement)
        {
            return Err(invalid(
                "assumptions require a unique nonblank statement and nonblank revisit_when".into(),
            ));
        }
    }
    let mut pairs = BTreeSet::new();
    for item in &record.tradeoffs {
        if item.benefit.trim().is_empty()
            || item.cost.trim().is_empty()
            || !pairs.insert((&item.benefit, &item.cost))
        {
            return Err(invalid(
                "tradeoffs require unique nonblank benefit and cost pairs".into(),
            ));
        }
    }
    let mut links = BTreeSet::new();
    for link in &mut record.evidence {
        link.path = normalize_path(path, &link.path).map_err(invalid)?;
        if link.description.trim().is_empty()
            || link
                .anchor
                .as_ref()
                .is_some_and(|a| a.trim().is_empty() || a.contains(['\r', '\n']))
            || !links.insert((&link.path, &link.anchor))
        {
            return Err(invalid(format!(
                "Invalid or duplicate evidence for {}: expected a description and optional single-line anchor",
                link.path
            )));
        }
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

fn validate_history(
    records: &BTreeMap<String, Decision>,
) -> Result<BTreeMap<String, String>, String> {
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
            if let Some(other) = replacements.insert(id.clone(), record.id.clone()) {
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
            current = &records[next];
        }
        checked.extend(chain);
    }
    Ok(replacements)
}

fn load(root: &Path) -> Result<Vec<Decision>, String> {
    let files: BTreeSet<_> = compiler::repository_files(root)?.into_iter().collect();
    let mut records = BTreeMap::<String, Decision>::new();
    for path in files.iter().filter(|p| p.ends_with(".decision.vitrifi")) {
        let mut record = parse(path, &compiler::read_inside(root, path)?).map_err(|e| {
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
        for link in &mut record.evidence {
            if !files.contains(&link.path) {
                return Err(format!(
                    "{path}: evidence file {} not found in repository; update the evidence path",
                    link.path
                ));
            }
            if let Some(anchor) = &link.anchor {
                let text = compiler::read_inside(root, &link.path)
                    .map_err(|e| format!("{path}: evidence: {e}"))?;
                let mut matches = text
                    .lines()
                    .enumerate()
                    .filter(|(_, line)| line.contains(anchor));
                let Some((index, _)) = matches.next() else {
                    return Err(format!(
                        "{path}: stale evidence: {anchor:?} not found in {}; update the anchor",
                        link.path
                    ));
                };
                if matches.next().is_some() {
                    return Err(format!(
                        "{path}: ambiguous evidence: {anchor:?} in {}; choose a unique line",
                        link.path
                    ));
                }
                link.line = Some(index + 1);
            }
        }
        records.insert(record.id.clone(), record);
    }
    let mut replacements = validate_history(&records)?;
    for record in records.values_mut() {
        record.superseded_by = replacements.remove(&record.id);
    }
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
                    || d.evidence.iter().any(|e| e.path == path)
            });
        }
        if records.is_empty() {
            return Err(format!(
                "No matching architecture decision: {query}. List available IDs and links with `vitrifi decisions`."
            ));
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
            for a in d.assumptions {
                println!(
                    "  Assumption: {}\n    Revisit when: {}",
                    a.statement, a.revisit_when
                );
            }
            for t in d.tradeoffs {
                println!("  Benefit: {}\n    Cost: {}", t.benefit, t.cost);
            }
            for e in d.evidence {
                let line = e.line.map(|n| format!(":{n}")).unwrap_or_default();
                println!("  Evidence: {}{} — {}", e.path, line, e.description);
            }
            if let Some(id) = d.superseded_by {
                println!("  Superseded by: {id} (see `vitrifi why {id}`)");
            }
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
