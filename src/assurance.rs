//! Claim ladder: declarations are not observations. A fresh, source-bound generated
//! view supports `derived`; explicit passing static results support `conformed`;
//! exact exercised obligations support `executed`. Only kernel replay of workflow
//! equivalence supports `proved`. These are scoped kinds of evidence, not scores.
mod proof;
mod runtime;
pub(crate) use proof::record_proof;
pub(crate) use runtime::record_execution;

use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use vitrifi::{compiler, derived, evidence, java, targets, workflows};

const CONFORM: &str = ".vitrifi/conformance.json";
const VIEWS: &str = ".vitrifi/derived-views.json";
const JAVA: &str = ".vitrifi/java-evidence.json";

fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn digest(v: &Value) -> String {
    compiler::hash_bytes(&serde_json::to_vec(v).unwrap())
}
fn read(root: &Path, path: &str) -> Option<Value> {
    let source = compiler::read_inside(root, path).ok()?;
    serde_json::from_str(&source).ok()
}
fn save(root: &Path, path: &str, mut data: Value) -> Result<(), String> {
    let Ok(revision) = compiler::workspace_digest(root) else {
        return Ok(());
    };
    data["workspace_revision"] = json!(revision);
    data["payload_sha256"] = json!(digest(&data));
    // An optional local cache must not change the command result on a read-only checkout.
    let _ = evidence::save(root, path.strip_prefix(".vitrifi/").unwrap(), &data);
    Ok(())
}
fn current(data: &Value, schema: &str, revision: Option<&str>) -> bool {
    if data["schema"] != schema
        || revision.is_none()
        || data["workspace_revision"].as_str() != revision
    {
        return false;
    }
    let mut payload = data.clone();
    payload.as_object_mut().unwrap().remove("payload_sha256");
    data["payload_sha256"] == digest(&payload)
}

pub(crate) fn record(
    root: &Path,
    set: &targets::TargetSet,
    analysis: &java::Analysis,
    report: &Value,
) -> Result<(), String> {
    if !matches!(report["status"].as_str(), Some("passed" | "failed"))
        || report["status"] != report["conformance"]["status"]
        || !set.current(root)
    {
        return Ok(());
    }
    let adapters: BTreeMap<_, _> = set
        .features
        .iter()
        .map(|f| (&f.path, &f.language))
        .collect();
    save(
        root,
        CONFORM,
        json!({"schema":"vitrifi.conformance/1","target":{"revision":set.revision,"files":set.files},"adapters":adapters,"source_revision":analysis.revision,"inputs":analysis.inputs,"selection":analysis.selection,"status":report["status"],"conformance":report["conformance"]}),
    )
}

pub(crate) fn record_views(root: &Path, analysis: &java::Analysis) -> Result<(), String> {
    let mut views = BTreeMap::new();
    let artifacts = java::artifacts(analysis)?;
    for (name, path) in java::output_paths(analysis)? {
        let source = compiler::read_inside(root, &path)?;
        if source != artifacts[&path] {
            return Err("Generated view changed during recording".into());
        }
        let feature = &analysis.program.features[&name];
        let roots: Vec<_> = feature
            .roots
            .iter()
            .map(|id| {
                let op = &analysis.program.operations[id].source;
                if op.language == "java" {
                    &op.symbol
                } else {
                    &op.id
                }
            })
            .collect();
        views.insert(
            name,
            json!({"path":path,"sha256":compiler::hash_bytes(source.as_bytes()),"roots":roots}),
        );
    }
    save(
        root,
        VIEWS,
        json!({"schema":"vitrifi.derived-views/1","source_revision":analysis.revision,"inputs":analysis.inputs,"selection":analysis.selection,"views":views}),
    )
}

// Never pass a filename from an unsigned receipt to the filesystem until it
// resolves to an ordinary, non-symlinked project input. No external classpaths.
fn local(root: &Path, path: &Path) -> bool {
    let path = root.join(path);
    path.starts_with(root)
        && !path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        && path.canonicalize().is_ok_and(|p| p == path)
}
fn file_hash(root: &Path, path: &Path) -> Option<String> {
    let full = root.join(path);
    if !local(root, path) || !full.is_file() {
        return None;
    }
    fs::read(full).ok().map(|b| compiler::hash_bytes(&b))
}
fn inputs_current(root: &Path, data: &Value, files: &[String]) -> bool {
    let Some(inputs) = data["inputs"].as_object().filter(|m| !m.is_empty()) else {
        return false;
    };
    if !data["selection"].is_null() {
        // Java revisions use portable content identities; selection paths and
        // workflow/target files are pinned independently in the inputs map.
        let mut identity = BTreeMap::new();
        for (key, hash) in inputs {
            let Some(hash) = hash.as_str() else {
                return false;
            };
            if key.starts_with("dependency:") {
                identity.insert(format!("dependency:{hash}"), hash.to_owned());
            } else if key.starts_with("java-source-set:")
                || (!key.starts_with("java-selection-path:") && key.ends_with(".java"))
            {
                identity.insert(key.clone(), hash.to_owned());
            }
        }
        if data.get("source_revision").unwrap_or(&data["revision"])
            != &compiler::content_digest(&identity)
            || !inputs.contains_key("workflow-selection")
        {
            return false;
        }

        let Ok(selection) = serde_json::from_value::<java::Selection>(data["selection"].clone())
        else {
            return false;
        };
        let Ok(source) = selection.source_root.strip_prefix(root) else {
            return false;
        };
        if !inputs.contains_key(&format!("java-source-set:{}", compiler::slash(source))) {
            return false;
        }
        for path in [&selection.analyzer, &selection.classpath_file] {
            if !inputs.contains_key(&format!("dependency:{}", path.display()))
                || !inputs.contains_key(&format!("java-selection-path:{}", path.display()))
            {
                return false;
            }
        }
        if !local(root, &selection.classpath_file) || !selection.classpath_file.is_file() {
            return false;
        }
        let Ok(cp) = fs::read_to_string(&selection.classpath_file) else {
            return false;
        };
        for entry in std::env::split_paths(cp.trim()).filter(|p| !p.as_os_str().is_empty()) {
            let path = root.join(entry);
            if !inputs.contains_key(&format!("dependency:{}", path.display()))
                || !inputs.contains_key(&format!("java-selection-path:{}", path.display()))
            {
                return false;
            }
        }
    }
    if data["selection"].is_null() && !inputs.keys().any(|k| k.starts_with("java-source-set:")) {
        let Ok(hashes) = serde_json::from_value::<BTreeMap<String, String>>(data["inputs"].clone())
        else {
            return false;
        };
        if data["source_revision"] != compiler::content_digest(&hashes) {
            return false;
        }
    }
    inputs.iter().all(|(key, hash)| {
        let Some(expected) = hash.as_str() else {
            return false;
        };
        if key == "workflow-selection" {
            return workflows::selection_digest(root).is_ok_and(|d| d == expected);
        }
        if let Some(path) = key.strip_prefix("java-source-set:") {
            let selected: Vec<_> = files
                .iter()
                .filter(|p| p.ends_with(".java") && Path::new(p).starts_with(path))
                .collect();
            return !selected.is_empty()
                && selected.iter().all(|p| inputs.contains_key(*p))
                && digest(&json!(selected)) == expected;
        }
        if let Some(path) = key.strip_prefix("java-selection-path:") {
            return local(root, Path::new(path))
                && compiler::hash_bytes(path.as_bytes()) == expected;
        }
        if key.starts_with("directory:") {
            return false;
        }
        let path = key.strip_prefix("dependency:").unwrap_or(key);
        file_hash(root, Path::new(path)).as_deref() == Some(expected)
    })
}
fn selection(root: &Path, data: &Value, files: &[String]) -> Option<targets::TargetSet> {
    let paths: Vec<PathBuf> = serde_json::from_value(data["target"]["files"].clone()).ok()?;
    if paths.is_empty() || paths.iter().any(|p| !files.contains(&compiler::slash(p))) {
        return None;
    }
    let set = targets::load(root, &paths).ok()?;
    (set.diagnostics.is_empty()
        && data["target"]["files"] == json!(set.files)
        && data["target"]["revision"] == set.revision)
        .then_some(set)
}

fn artifact(root: &Path, path: &str, fresh: bool, reason: &str) -> Value {
    json!({"path":path,"sha256":file_hash(root,Path::new(path)),"fresh":fresh,"reason":reason})
}
fn claim(feature: &Value, subject: &str, kind: &str) -> Value {
    let name = text(&feature["name"]);
    let id = if subject.is_empty() {
        format!("{name}#{kind}")
    } else {
        format!("{name}::{subject}#{kind}")
    };
    json!({"id":id,"feature":name,"path":feature["path"],"subject":subject,"kind":kind,"level":"declared","status":"unchecked","provenance":"authored declaration","limits":[],"evidence":[],"next":""})
}
fn add(row: &mut Value, key: &str, value: Value) {
    row[key].as_array_mut().unwrap().push(value);
}
fn promote(row: &mut Value, level: &str, provenance: &str) {
    row["level"] = json!(level);
    row["status"] = json!("passed");
    row["provenance"] = json!(provenance);
}

struct Records<'a> {
    root: &'a Path,
    views: Value,
    views_current: bool,
    conform: Value,
    conform_current: bool,
    execution: Option<Value>,
}
impl<'a> Records<'a> {
    fn load(root: &'a Path, files: &[String], revision: Option<&str>) -> Self {
        let views = read(root, VIEWS).unwrap_or_default();
        let views_current = current(&views, "vitrifi.derived-views/1", revision)
            && inputs_current(root, &views, files);
        let conform = read(root, CONFORM).unwrap_or_default();
        let conform_current = current(&conform, "vitrifi.conformance/1", revision)
            && inputs_current(root, &conform, files)
            && selection(root, &conform, files).is_some();
        let execution = runtime::verified(root, files, revision);
        Self {
            root,
            views,
            views_current,
            conform,
            conform_current,
            execution,
        }
    }
    fn assess(&self, feature: &Value, op: Option<&Value>, policy: Option<&Value>, row: &mut Value) {
        let name = text(&feature["name"]);
        let path = text(&feature["path"]);
        let java = feature["language"] == "java";
        add(
            row,
            "limits",
            json!(if java {
                "Source-visible calls and supported SQL mappings only"
            } else {
                "Syntax adapter only; runtime evidence unsupported for language"
            }),
        );
        row["next"] = json!(format!("vitrifi conform --target {path}"));
        let view = &self.views["views"][name];
        // The generated effect graph is not a check of independently authored
        // policies, boundary permissions or completeness of the public API.
        if let Some(view_path) = view["path"]
            .as_str()
            .filter(|_| row["kind"] == "operation_effects")
        {
            let fresh = self.views_current
                && compiler::read_inside(self.root, view_path).is_ok_and(|s| {
                    s.starts_with(derived::GENERATED_MARKER)
                        && compiler::hash_bytes(s.as_bytes()) == view["sha256"]
                })
                && op.is_none_or(|op| rows(&view["roots"]).any(|r| *r == op["binding"]));
            add(
                row,
                "evidence",
                artifact(
                    self.root,
                    view_path,
                    fresh,
                    if fresh {
                        "source-bound generated snapshot"
                    } else {
                        "snapshot, inputs or binding changed or unavailable"
                    },
                ),
            );
            if fresh {
                promote(row, "derived", "generated source facts");
                row["status"] = json!("unchecked");
            } else {
                row["status"] = json!("stale");
            }
        }
        let data = &self.conform;
        let report = &data["conformance"];
        if rows(&data["target"]["files"]).any(|p| p == path) {
            let fresh = self.conform_current && data["adapters"][path] == feature["language"];
            add(
                row,
                "evidence",
                artifact(
                    self.root,
                    CONFORM,
                    fresh,
                    if fresh {
                        "matching target and analysis inputs"
                    } else {
                        "record, target or analysis inputs changed or unavailable"
                    },
                ),
            );
            if !fresh {
                row["status"] = json!("stale");
            } else {
                let operation = |o: &Value| {
                    o["feature"] == name && op.is_some_and(|op| o["binding"] == op["binding"])
                };
                let found = op.is_none_or(|op| {
                    rows(&report["operations"]).any(|o| {
                        operation(o) && o["name"] == op["name"] && o["policies"] == op["policies"]
                    })
                });
                let result = policy.and_then(|p| {
                    rows(&report["policy_results"]).find(|r| {
                        operation(r) && r["operation"] == row["subject"] && r["policy"] == *p
                    })
                });
                let passed = report["status"] == "passed"
                    && data["status"] == "passed"
                    && report["diagnostics"] == json!([])
                    && found;
                if let Some(result) = result {
                    row["static_status"] = result["status"].clone();
                }
                if result.is_some_and(|r| r["status"] == "violated")
                    || rows(&report["diagnostics"]).any(|d| {
                        d["location"]["path"] == path
                            && match text(&row["kind"]) {
                                "operation_effects" => {
                                    d["code"] == "TARGET_EFFECT_EXCEEDED"
                                        && op.is_some_and(|o| d["location"] == o["location"])
                                }
                                "boundary_dependencies" => {
                                    d["code"] == "TARGET_DEPENDENCY_EXCEEDED"
                                        && op.is_some_and(|o| d["location"] == o["location"])
                                }
                                "public_api_coverage" => matches!(
                                    d["code"].as_str(),
                                    Some("TARGET_UNDECLARED_ENTRY" | "TARGET_MISSING_ENTRY")
                                ),
                                _ => false,
                            }
                    })
                {
                    row["status"] = json!("violated");
                    row["provenance"] = json!("recorded static violation");
                    return;
                } else if !passed {
                    // An operation in the report establishes a binding, not a
                    // verdict. Only an exact policy result has its own status.
                    row["status"] = match result.map(|r| text(&r["status"])) {
                        Some("passed")
                            if found
                                && !rows(&report["diagnostics"]).any(|d| {
                                    op.is_some_and(|o| d["location"] == o["location"])
                                }) =>
                        {
                            json!("passed")
                        }
                        Some("runtime_required") => json!("runtime_required"),
                        _ => json!("unknown"),
                    };
                    row["provenance"] =
                        json!("aggregate conformance failed; no conformance promotion");
                    return;
                } else if policy.is_none() || result.is_some_and(|r| r["status"] == "passed") {
                    promote(row, "conformed", "recorded target conformance");
                    row["next"] = json!("");
                } else if result.is_some_and(|r| r["status"] == "runtime_required") {
                    row["status"] = json!("runtime_required");
                    row["provenance"] = json!("static check requires an exercised path");
                } else {
                    row["status"] = json!("unknown");
                    return;
                }
            }
        }
        let Some(op) = op.filter(|_| java && row["kind"] != "boundary_dependencies") else {
            return;
        };
        if row["level"] == "conformed" || row["status"] == "runtime_required" {
            row["next"] = json!(format!("vitrifi verify --target {path} -- mvn test"));
        }
        if let Some(report) = &self.execution {
            if runtime::exercised(report, feature, op, policy) {
                promote(row, "executed", "instrumented target verification");
                add(
                    row,
                    "evidence",
                    artifact(self.root, JAVA, true, "matching invocation and obligation"),
                );
                add(
                    row,
                    "limits",
                    json!("Captured synchronous scenarios only, not untested paths"),
                );
                row["next"] = json!("");
            }
        } else if self.root.join(JAVA).is_file() {
            add(
                row,
                "evidence",
                artifact(
                    self.root,
                    JAVA,
                    false,
                    "missing receipt, stale, failed or unverifiable Java inputs",
                ),
            );
        }
    }
}
fn requirement(root: &Path, feature: &Value, req: &Value, authored: &Value) -> Value {
    let id = text(&req["id"]);
    let mut row = claim(feature, id.rsplit("::").next().unwrap_or(id), "requirement");
    row["id"] = json!(id);
    row["status"] = req["status"].clone();
    row["checks"] = req["checks"].clone();
    row["text"] = req["text"].clone();
    row["limits"] = json!([
        "Unsigned check exit codes support authored links; they do not prove the requirement"
    ]);
    row["next"] = json!("vitrifi verify");
    let checked = req["status"] == "passed"
        && rows(&authored["requirements"]).any(|r| {
            r["id"] == id
                && r["text"] == req["text"]
                && r["status"] == "covered_by_passing_checks"
                && r["checks"].as_array().map(Vec::len) == req["checks"].as_array().map(Vec::len)
                && rows(&req["checks"]).all(|c| {
                    rows(&r["checks"]).any(|v| *v == c["id"])
                        && rows(&authored["results"]).any(|result| {
                            result["id"] == c["id"]
                                && result["exit_code"] == 0
                                && result["status"] == "passed"
                        })
                })
        });
    if checked {
        promote(&mut row, "executed", "linked verification checks");
        row["next"] = json!("");
    }
    if !authored.is_null() {
        add(
            &mut row,
            "evidence",
            artifact(
                root,
                ".vitrifi/evidence.json",
                checked,
                if checked {
                    "all linked checks passed"
                } else {
                    "missing, stale or unsuccessful checks"
                },
            ),
        );
    }
    row
}

pub(crate) fn ladder(root: &Path, files: &[String], workspace: &Value) -> Value {
    let revision = if root.join(".vitrifi").is_dir() {
        compiler::workspace_digest(root).ok()
    } else {
        None
    };
    let records = Records::load(root, files, revision.as_deref());
    let authored = read(root, ".vitrifi/evidence.json").unwrap_or_default();
    let mut ladder = vec![];
    for f in rows(&workspace["features"]) {
        let start = ladder.len();
        let target = f["kind"] == "target";
        if target {
            let mut row = claim(f, "", "public_api_coverage");
            row["coverage"] = f["coverage"].clone();
            records.assess(f, None, None, &mut row);
            ladder.push(row);
        } else if f["kind"] == "workflow" {
            ladder.push(proof::equivalence(root, files, revision.as_deref(), f));
        } else {
            for req in rows(&workspace["claims"]).filter(|c| c["path"] == f["path"]) {
                ladder.push(requirement(root, f, req, &authored));
            }
            for b in rows(&f["boundaries"]) {
                let mut row = claim(f, text(&b["name"]), "boundary_dependencies");
                row["allows"] = b["allows"].clone();
                row["next"] = json!("vitrifi check");
                ladder.push(row);
            }
        }
        for op in rows(&f["operations"]) {
            let name = text(&op["name"]);
            let mut effects = claim(f, name, "operation_effects");
            effects["effects"] = op["effects"].clone();
            if target {
                records.assess(f, Some(op), None, &mut effects);
            } else {
                effects["next"] = json!("Author an independent target to check effect bounds");
            }
            ladder.push(effects);
            if target {
                let mut deps = claim(f, name, "boundary_dependencies");
                deps["allows"] = op["dependencies"].clone();
                records.assess(f, Some(op), None, &mut deps);
                ladder.push(deps);
            }
            for p in rows(&op["policies"]).cloned().chain(
                rows(&op["no_effect_on_rejection"])
                    .map(|e| json!({"kind":"no_effect_on_rejection","effect":e})),
            ) {
                let mut row = claim(f, name, &format!("policy:{}", text(&p["kind"])));
                row["id"] = json!(format!(
                    "{}[{} {}]",
                    text(&row["id"]),
                    text(&p["effect"]["action"]),
                    text(&p["effect"]["resource"])
                ));
                row["policy"] = p.clone();
                if target {
                    records.assess(f, Some(op), Some(&p), &mut row);
                } else {
                    row["next"] = json!("vitrifi workflow verify -- mvn test");
                }
                ladder.push(row);
            }
        }
        if rows(&workspace["assurance"])
            .any(|a| a["path"] == f["path"] && a["static_status"] == "failed")
        {
            for row in &mut ladder[start..] {
                row["level"] = json!("declared");
                row["status"] = json!("invalid");
                row["provenance"] = json!("contract diagnostics");
            }
        }
    }
    for d in rows(&workspace["decisions"]) {
        let mut row = claim(
            &json!({"name":text(&d["feature"]),"path":d["path"]}),
            text(&d["id"]),
            "decision",
        );
        row["status"] = d["status"].clone();
        row["limits"] = json!(["Rationale requires human review"]);
        row["next"] = json!("Review the recorded rationale");
        ladder.push(row);
    }
    Value::Array(ladder)
}
