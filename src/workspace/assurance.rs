use super::{Finding, Workspace};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
use vitrifi::compiler;

// Read only local summaries. In particular, a Java record may name arbitrary
// external dependency files; a map must not follow paths supplied by a record.
fn record(
    root: &Path,
    path: &str,
    revision: &mut Option<Result<String, String>>,
) -> (&'static str, Value) {
    if matches!(root.join(path).try_exists(), Ok(false)) {
        return ("missing", Value::Null);
    }
    let Ok(data) = compiler::read_inside(root, path)
        .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string()))
    else {
        return ("invalid", Value::Null);
    };
    let (Some(hash), Some(status)) = (data["workspace_revision"].as_str(), data["status"].as_str())
    else {
        return ("invalid", Value::Null);
    };
    let Ok(current) = revision.get_or_insert_with(|| compiler::workspace_digest(root)) else {
        return ("unknown", Value::Null);
    };
    let state = if hash != current || data["fresh"] == false || status == "stale" {
        "stale"
    } else if path.ends_with("java-evidence.json") {
        "unverified"
    } else if data["fresh"] != true || !data["results"].is_array() {
        "invalid"
    } else {
        match status {
            "passed" => "passed",
            "failed" => "failed",
            "not_run" => "not_run",
            _ => "invalid",
        }
    };
    (state, data)
}

// The highest state wins across the checks covering a claim. An empty set
// is missing evidence, not a vacuous pass.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum CheckStatus {
    Passed,
    Missing,
    Stale,
    Failed,
}

fn check_results<'a>(state: &str, record: &'a Value) -> BTreeMap<&'a str, CheckStatus> {
    let mut results = BTreeMap::new();
    for result in record["results"].as_array().into_iter().flatten() {
        let Some(id) = result["id"].as_str() else {
            continue;
        };
        let status = match (state, result["status"].as_str()) {
            ("stale", Some(_)) => CheckStatus::Stale,
            ("passed" | "failed", Some("passed")) => CheckStatus::Passed,
            ("passed" | "failed", Some("failed" | "timeout")) => CheckStatus::Failed,
            _ => CheckStatus::Missing,
        };
        results
            .entry(id)
            .and_modify(|s| *s = CheckStatus::Missing)
            .or_insert(status);
    }
    results
}

impl Workspace {
    pub(super) fn assess(&mut self, root: &Path) {
        let mut revision = None;
        let mut state = "missing";
        let mut authored = Value::Null;
        for (kind, path) in [
            ("authored", ".vitrifi/evidence.json"),
            ("java", ".vitrifi/java-evidence.json"),
        ] {
            if !self.features.iter().any(|f| {
                if kind == "authored" {
                    f.kind == "authored"
                } else {
                    f.kind == "workflow" || f.details["language"] == "java"
                }
            }) {
                continue;
            }
            let (status, record) = record(root, path, &mut revision);
            self.evidence.push(json!({
                "kind":kind, "path":path, "status":status,
                "recorded_status":record["status"].as_str(),
                "workspace_revision":record["workspace_revision"].as_str(),
            }));
            if kind == "authored" {
                state = status;
                authored = record;
            }
            if status != "passed" && status != "failed" {
                self.unknown(
                    path,
                    "EVIDENCE_GAP",
                    &format!("{kind} verification: {status}"),
                );
            }
        }
        let results = check_results(state, &authored);
        let status_for = |id: &str| results.get(id).copied().unwrap_or(CheckStatus::Missing);
        let mut coverage = BTreeMap::<&str, BTreeMap<&str, CheckStatus>>::new();
        for edge in self.edges.iter().filter(|e| e.relation == "covers") {
            coverage
                .entry(&edge.to)
                .or_default()
                .insert(&edge.from, status_for(&edge.from));
        }
        for feature in &self.features {
            let finding = |code, message| Finding {
                path: feature.path.clone(),
                code,
                message,
            };
            let invalid = self.diagnostics.iter().any(|d| {
                d.location.path == feature.path
                    || self
                        .ownership
                        .iter()
                        .any(|o| o.contract == feature.path && o.path == d.location.path)
            });
            let static_status = if invalid {
                "failed"
            } else if feature.kind == "authored" {
                "compiled"
            } else {
                "linted"
            };
            let runtime_status = if feature.kind == "authored" {
                for req in &feature.requirements {
                    let id = format!(
                        "{}::{}",
                        feature.name,
                        req["name"].as_str().unwrap_or_default()
                    );
                    let linked = coverage.get(id.as_str());
                    let checks: Vec<_> = linked
                        .into_iter()
                        .flatten()
                        .map(|(id, status)| json!({"id":id,"status":status}))
                        .collect();
                    let status = linked
                        .and_then(|checks| checks.values().max().copied())
                        .unwrap_or(CheckStatus::Missing);
                    self.claims.push(json!({
                        "id":id,"text":req["text"],"feature":feature.name,"path":feature.path,
                        "location":req["location"],"checks":checks,"status":status,
                    }));
                    if linked.is_none() {
                        self.unknowns.insert(finding(
                            "UNCOVERED_REQUIREMENT",
                            format!("{id} has no linked check"),
                        ));
                    } else if status == CheckStatus::Missing {
                        self.unknowns.insert(finding(
                            "CLAIM_EVIDENCE_GAP",
                            format!("{id} lacks matching results for all linked checks"),
                        ));
                    }
                }
                for question in feature.details["questions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    self.unknowns
                        .insert(finding("OPEN_QUESTION", question.into()));
                }
                let checks = feature.checks.iter().map(|check| {
                    status_for(&format!(
                        "{}::{}",
                        feature.name,
                        check["name"].as_str().unwrap_or_default()
                    ))
                });
                match checks.max() {
                    Some(CheckStatus::Failed) => "failed",
                    Some(CheckStatus::Passed) => "passed",
                    Some(CheckStatus::Stale) => "stale",
                    Some(CheckStatus::Missing) => "missing",
                    None => "not_run",
                }
            } else {
                let advice = if feature.kind == "target" {
                    "Run conform to check implementation agreement"
                } else {
                    "Run workflow check to check native actions and emitted code"
                };
                self.unknowns
                    .insert(finding("IMPLEMENTATION_UNCHECKED", advice.into()));
                "unknown"
            };
            if runtime_status == "failed" {
                self.risks.insert(finding(
                    "CHECK_FAILED",
                    format!("{} has a failed recorded check", feature.name),
                ));
            }
            if matches!(runtime_status, "not_run" | "missing") && feature.kind == "authored" {
                self.unknowns.insert(finding(
                    "CHECK_GAP",
                    format!("{} lacks complete check results", feature.name),
                ));
            }
            for op in &feature.operations {
                for effect in op["effects"].as_array().into_iter().flatten() {
                    let action = effect["action"].as_str().unwrap_or_default();
                    if !matches!(action, "read" | "db.read" | "fs.read") {
                        let resource = effect["resource"]
                            .as_str()
                            .or_else(|| effect["resource"]["name"].as_str())
                            .unwrap_or("unknown");
                        self.risks.insert(finding(
                            "EFFECT_BOUND",
                            format!(
                                "{}::{} permits {action} {resource}",
                                feature.name,
                                op["name"].as_str().unwrap_or_default()
                            ),
                        ));
                    }
                }
            }
            self.assurance.push(json!({
                "feature":feature.name, "path":feature.path, "kind":feature.kind,
                "static_status":static_status, "runtime_status":runtime_status,
                "proof_status":"not_checked", "policy_status":"not_checked",
            }));
        }
        self.limitations.insert("Ownership is inferred from declarations and syntax, not people, runtime wiring or exclusive responsibility. Effect bounds are not observed effects.".into());
        self.limitations.insert("No host code, tests, javac analysis or conformance run here. The ladder checks existing records and may replay abstract workflow laws. Local check records are unsigned, scoped to exercised checks and nonignored workspace inputs; Java dependency freshness requires evidence --java.".into());
        self.status = if !self.diagnostics.is_empty()
            || self.claims.iter().any(|c| c["status"] == "failed")
            || self
                .assurance
                .iter()
                .any(|a| a["runtime_status"] == "failed")
        {
            "failed"
        } else if !self.unknowns.is_empty() {
            "incomplete"
        } else {
            "passed"
        };
    }
}
