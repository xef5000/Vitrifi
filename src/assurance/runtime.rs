use super::*;
const RECEIPT: &str = ".vitrifi/target-execution.json";
const SCHEMA: &str = "vitrifi.target-execution/1";

pub(crate) fn record_execution(root: &Path, verified: &Value) -> Result<(), String> {
    if verified["status"] != "passed" || verified["fresh"] != true || verified["target"].is_null() {
        return Ok(());
    }
    save(
        root,
        RECEIPT,
        json!({"schema":SCHEMA,"report_sha256":digest(verified),"target":verified["target"],"session_id":verified["runtime"]["session_id"]}),
    )
}

pub(super) fn verified(root: &Path, files: &[String], revision: Option<&str>) -> Option<Value> {
    let receipt = read(root, RECEIPT)?;
    if !current(&receipt, SCHEMA, revision) {
        return None;
    }
    let report = read(root, JAVA)?;
    let run = &report["runtime"];
    if receipt["report_sha256"] != digest(&report)
        || receipt["session_id"] != run["session_id"]
        || receipt["target"] != report["target"]
        || report["workspace_revision"].as_str() != revision
        || report["status"] != "passed"
        || report["fresh"] != true
        || report["exit_code"] != 0
        || report["evidence_gaps"] != json!([])
        || run["schema_version"] != 1
        || run["complete"] != true
        || run["status"] != "passed"
        || !text(&run["session_id"]).starts_with("vitrifi-")
        || run["violations"] != json!([])
        || run["gaps"] != json!([])
        || !run["scenarios"]
            .as_array()?
            .iter()
            .all(|s| s["outcome"] == "passed" && !text(&s["name"]).is_empty())
    {
        return None;
    }
    let set = selection(root, &report, files)?;
    if set
        .inputs
        .iter()
        .any(|(path, hash)| report["inputs"][path] != *hash)
        || report["selection"].is_null()
        || !inputs_current(root, &report, files)
    {
        return None;
    }
    // Match Java's discovery gate without reopening an untrusted evidence file
    // between path validation and hashing (the CLI verifier re-reads it).
    if !report["discovered_targets"].is_null()
        && report["discovered_targets"] != json!(targets::discover(root).ok()?)
    {
        return None;
    }
    Some(report)
}

pub(super) fn exercised(
    report: &Value,
    feature: &Value,
    op: &Value,
    policy: Option<&Value>,
) -> bool {
    let matches = |v: &Value| v["feature"] == feature["name"] && v["method"] == op["binding"];
    if !rows(&report["target"]["files"]).any(|p| p == &feature["path"])
        || !rows(&report["target"]["entries"])
            .any(|e| matches(e) && e["policies"] == op["policies"])
    {
        return false;
    }
    let run = &report["runtime"];
    let mut observed = false;
    for call in rows(&run["invocations"]).filter(|v| matches(v)) {
        if !rows(&run["scenarios"]).any(|s| s["name"] == call["scenario"])
            || !matches!(call["outcome"].as_str(), Some("returned" | "threw"))
            || !call["events"].is_array()
            || rows(&call["events"]).any(|e| {
                !rows(&op["effects"]).any(|allowed| {
                    allowed["action"] == e["action"] && allowed["resource"] == e["resource"]
                })
            })
        {
            return false;
        }
        let Some(p) = policy else {
            observed = true;
            continue;
        };
        if (p["kind"] != "forbid" && call["outcome"] != "threw")
            || (p["kind"] == "no_effect_on_rejection"
                && call["error_type"] != "dev.vitrifi.workflow.Rejected")
        {
            continue;
        }
        let effect = |e: &Value| {
            e["action"] == p["effect"]["action"] && e["resource"] == p["effect"]["resource"]
        };
        let covered = |e: &Value| {
            matches(e) && effect(e) && e["kind"] == p["kind"] && e["status"] == "passed"
        };
        if rows(&call["events"]).any(effect)
            || !rows(&call["policies"]).any(covered)
            || !rows(&run["policy_coverage"]).any(covered)
        {
            return false;
        }
        observed = true;
    }
    observed
}
