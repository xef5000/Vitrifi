//! Structural comparisons and read-only preflight for approved architecture.
mod git;
mod review;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::Path,
};
use vitrifi::{compiler, parser, target, workflow};

const LOCK: &str = "vitrifi.lock";
type Document = BTreeMap<String, Value>;
type Snapshot = BTreeMap<String, Document>;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    version: u32,
    files: BTreeMap<String, String>,
}

fn selected(path: &str, entry: Option<&str>) -> bool {
    path.ends_with(".vitrifi") && entry.is_none_or(|p| p == path)
        // Match compiler discovery for committed trees, too.
        && !path.split('/').any(|part| matches!(part, ".git"|".vitrifi"|".venv"|"venv"|"node_modules"|"vendor"|"target"|"build"|"dist"|".toolchain"|"__pycache__") || part.ends_with(".egg-info"))
}

// A marker can identify an ordinary generated view, never an authored dialect.
fn authored(path: &str, source: &str) -> bool {
    path == LOCK
        || path.ends_with(".target.vitrifi")
        || path.ends_with(".workflow.vitrifi")
        || path.ends_with(".decision.vitrifi")
        || !source.starts_with(vitrifi::derived::GENERATED_MARKER)
}

fn normalize(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("location");
            for (key, field) in fields {
                normalize(field);
                // Do not reorder parameters, command argv, or executable statements.
                if matches!(
                    key.as_str(),
                    "effects"
                        | "requires"
                        | "ensures"
                        | "calls"
                        | "allows"
                        | "covers"
                        | "imports"
                        | "dependencies"
                        | "policies"
                        | "classes"
                        | "paths"
                        | "no_effect_on_rejection"
                ) {
                    if let Some(list) = field.as_array_mut() {
                        list.sort_by_cached_key(Value::to_string);
                    }
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        _ => {}
    }
}

fn document(path: &str, source: &str) -> Result<Document, String> {
    if path.ends_with(".decision.vitrifi") {
        let record =
            json!(crate::decisions::parse(path, source)
                .map_err(|e| format!("{path}: {}", e.message))?);
        return Ok(Document::from([("decision".into(), record)]));
    }
    let mut tree = if path.ends_with(".target.vitrifi") {
        target::parse_syntax(path, source).map(|v| json!(v))
    } else if path.ends_with(".workflow.vitrifi") {
        workflow::parse(path, source).map(|v| json!(v))
    } else {
        parser::parse(path, source).map(|v| json!(v))
    }
    .map_err(|errors| format!("Cannot compare {path}: {}", json!(errors)))?;
    normalize(&mut tree);
    let mut fields = Document::new();
    let object = tree.as_object_mut().ok_or("Expected a module")?;
    object.remove("path");
    for (collection, kind) in [
        ("declarations", "declaration"),
        ("resources", "resource"),
        ("operations", "operation"),
        ("boundaries", "boundary"),
        ("leaves", "leaf"),
    ] {
        if let Some(Value::Array(items)) = object.remove(collection) {
            for item in items {
                let kind = item
                    .pointer("/body/kind")
                    .and_then(Value::as_str)
                    .unwrap_or(kind);
                let key = format!(
                    "{kind} {}",
                    item["name"].as_str().ok_or("Missing declaration name")?
                );
                if fields.insert(key.clone(), item).is_some() {
                    return Err(format!("Duplicate {key} in {path}"));
                }
            }
        }
    }
    fields.extend(std::mem::take(object));
    Ok(fields)
}

fn current<T>(
    root: &Path,
    entry: Option<&str>,
    mut convert: impl FnMut(&str, &str) -> Result<T, String>,
) -> Result<BTreeMap<String, T>, String> {
    let mut result = BTreeMap::new();
    for path in compiler::repository_files(root)?
        .into_iter()
        .filter(|path| selected(path, entry))
    {
        let source = compiler::read_inside(root, &path)?;
        if authored(&path, &source) {
            let value = convert(&path, &source)?;
            result.insert(path, value);
        }
    }
    Ok(result)
}

fn delta<'a, T: PartialEq>(
    before: &'a BTreeMap<String, T>,
    after: &'a BTreeMap<String, T>,
) -> impl Iterator<Item = (&'a String, &'static str)> {
    before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|key| {
            let change = match (before.get(key), after.get(key)) {
                (None, Some(_)) => "added",
                (Some(_), None) => "removed",
                (a, b) if a != b => "modified",
                _ => return None,
            };
            Some((key, change))
        })
}

fn changes(before: &Snapshot, after: &Snapshot) -> Vec<Value> {
    let mut result = vec![];
    let empty = Document::new();
    for (path, _) in delta(before, after) {
        let old = before.get(path).unwrap_or(&empty);
        let new = after.get(path).unwrap_or(&empty);
        for (key, change) in delta(old, new) {
            let hints = review::hints(key, old.get(key), new.get(key));
            let severity = review::LEVELS
                .into_iter()
                .find(|level| hints.iter().any(|h| h["severity"] == *level))
                .unwrap_or("editorial");
            result.push(json!({
                "path":path,"declaration":key,"change":change,"severity":severity,
                "review_hints":hints,"before":old.get(key),"after":new.get(key)
            }));
        }
    }
    result
}

pub fn diff(root: &Path, base: &str) -> Result<Value, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    compare(&root, base, None)
}

fn compare(root: &Path, base: &str, entry: Option<&str>) -> Result<Value, String> {
    let revision = git::merge_base(root, base)?;
    let old = git::snapshot(root, &revision, entry, false, document)?;
    let new = current(root, entry, document)?;
    let changes = changes(&old, &new);
    let severities: Vec<_> = review::LEVELS
        .into_iter()
        .filter(|level| {
            changes.iter().any(|c| {
                c["severity"] == *level
                    || c["review_hints"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|hint| hint["severity"] == *level)
            })
        })
        .collect();
    Ok(
        json!({"base":revision,"changes":changes,"severity":severities.first(),"severities":severities,
        "status":if changes.is_empty(){"unchanged"}else{"changed"}}),
    )
}

fn fingerprint(_: &str, source: &str) -> Result<String, String> {
    Ok(compiler::hash_bytes(source.as_bytes()))
}

fn drift(base: Option<&str>, changes: Vec<Value>) -> Value {
    let message = if changes.iter().any(|c| c["change"] == "uncovered_import") {
        "Imported architecture outside the approved inventory. Move imports into discoverable authored files before pinning."
    } else if base.is_some() {
        "Architecture or lock differs from the merge base. Review and authorize spec edits separately."
    } else {
        "Architecture drift: review the changes before running vitrifi pin --accept."
    };
    let diagnostics: Vec<_> = changes
        .iter()
        .map(|change| {
            let path = change["path"].as_str().unwrap_or(LOCK);
            let kind = change["change"].as_str().unwrap_or("changed");
            json!({"code":"SPEC_EDIT_UNACCEPTED", "message":format!("{path} {kind}. {message}"),
            "location":compiler::location(path)})
        })
        .collect();
    json!({"status":"drift", "base":base, "changes":changes, "message":message,
        "executed":false, "diagnostics":diagnostics})
}

pub fn gate(root: &Path, base: Option<&str>) -> Result<Option<Value>, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    // Every discovered module is inspected, so the first edge leaving the
    // inventory is caught even on a transitive or cyclic import path. The
    // compiler follows imports only for modules successfully parsed here.
    let mut imports = BTreeSet::new();
    let mut live = current(&root, None, |path, source| {
        if let Ok(module) = parser::parse(path, source) {
            for import in module.imports {
                if let Ok(target) = compiler::relative_path(path, &import.path) {
                    if target.ends_with(".vitrifi") {
                        imports.insert(target);
                    }
                }
            }
        }
        fingerprint(path, source)
    })?;
    let revision = base.map(|b| git::merge_base(&root, b)).transpose()?;
    let lock = root.join(LOCK);
    let present = lock.try_exists().map_err(|e| e.to_string())?;
    if lock.is_symlink() || (present && !lock.is_file()) {
        return Err(format!("Expected a regular {LOCK} file"));
    }
    let approved = if let Some(commit) = revision.as_deref() {
        if present {
            live.insert(
                LOCK.into(),
                fingerprint(LOCK, &compiler::read_inside(&root, LOCK)?)?,
            );
        }
        git::snapshot(&root, commit, None, true, fingerprint)?
    } else {
        if !present {
            return Ok(Some(drift(
                None,
                vec![json!({"path":LOCK,"change":"missing"})],
            )));
        }
        let approved: Lock = serde_json::from_str(&compiler::read_inside(&root, LOCK)?)
            .map_err(|e| format!("Invalid {LOCK}: {e}"))?;
        if approved.version != 1 {
            return Err(format!("Unsupported {LOCK} version"));
        }
        approved.files
    };
    let mut changes = delta(&approved, &live).map(|(path, change)| {
        json!({"path":path, "change":change, "before":approved.get(path), "after":live.get(path)})
    }).collect::<Vec<_>>();
    for path in imports {
        if !live.contains_key(&path) && !approved.contains_key(&path) {
            changes.push(json!({"path":path,"change":"uncovered_import"}));
        }
    }
    Ok((!changes.is_empty()).then(|| drift(revision.as_deref(), changes)))
}

fn accept(root: &Path) -> Result<Value, String> {
    let files = current(root, None, fingerprint)?;
    let count = files.len();
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut file, &Lock { version: 1, files })
        .map_err(|e| e.to_string())?;
    writeln!(file).map_err(|e| e.to_string())?;
    if file.as_file().metadata().map_err(|e| e.to_string())?.len() > 2_000_000 {
        return Err(format!("{LOCK} exceeds the 2 MB source limit"));
    }
    file.persist(root.join(LOCK)).map_err(|e| e.to_string())?;
    Ok(json!({"status":"accepted","lock":LOCK,"files":count}))
}

fn print_changes(report: &Value) {
    if let Some(changes) = report["changes"].as_array() {
        for c in changes {
            println!(
                "  {} {} {}{}",
                c["change"].as_str().unwrap_or_default(),
                c["path"].as_str().unwrap_or_default(),
                c["declaration"].as_str().unwrap_or_default(),
                c["severity"]
                    .as_str()
                    .map(|s| format!(" [{s}]"))
                    .unwrap_or_default()
            );
            for hint in c["review_hints"].as_array().into_iter().flatten() {
                println!("    review: {hint}");
            }
            if c["change"] == "modified" {
                println!("    {} -> {}", c["before"], c["after"]);
            }
        }
    }
}

pub fn run(
    command: &str,
    root: &Path,
    entry: Option<&Path>,
    base: Option<&str>,
    json: bool,
    fail_on: Option<&str>,
) -> Result<u8, String> {
    if fail_on.is_some()
        && (command != "diff" || !matches!(fail_on, Some("widening" | "breaking" | "any")))
    {
        return Err("Expected diff --fail-on widening|breaking|any".into());
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let path = entry
        .map(|p| {
            let relative = if p.is_absolute() {
                p.strip_prefix(&root).map_err(|_| "Entry outside root")?
            } else {
                p
            };
            compiler::relative_path(
                "entry.vitrifi",
                relative.to_str().ok_or("Expected UTF-8 path")?,
            )
        })
        .transpose()?;
    let entry = path.as_deref();
    if entry.is_some_and(|p| !selected(p, None)) {
        return Err("Expected a .vitrifi file".into());
    }
    let report = match command {
        "diff" => {
            let base = base.ok_or("diff requires --base REF")?;
            if entry.is_none() {
                diff(&root, base)?
            } else {
                compare(&root, base, entry)?
            }
        }
        "history" => json!({"history":git::history(&root,entry)?}),
        "pin-accept" if base.is_some() || entry.is_some() => {
            return Err("pin --accept applies to the entire root without --base".into())
        }
        "pin-accept" => accept(&root)?,
        "pin" | "pinned" => match gate(&root, base)? {
            Some(report) => report,
            None if command == "pinned" => return Ok(0),
            None => json!({"status":"pinned"}),
        },
        _ => return Err(format!("Unknown trust command {command}")),
    };
    if json {
        println!("{report}");
    } else if let Some(items) = report["history"].as_array() {
        println!("{} architecture revisions", items.len());
        for item in items {
            println!(
                "{} {} {}",
                item["commit"].as_str().unwrap_or_default(),
                item["date"].as_str().unwrap_or_default(),
                item["subject"].as_str().unwrap_or_default()
            );
            print_changes(item);
        }
    } else {
        println!(
            "Architecture: {}",
            report["message"]
                .as_str()
                .unwrap_or_else(|| report["status"].as_str().unwrap_or_default())
        );
        print_changes(&report);
    }
    let rejected = match fail_on {
        Some("any") => report["status"] == "changed",
        Some(level) => report["severities"]
            .as_array()
            .is_some_and(|levels| levels.iter().any(|v| v == level)),
        None => false,
    };
    Ok(if rejected || report["status"] == "drift" {
        3
    } else {
        0
    })
}
