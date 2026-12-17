//! Offline observations, independent of the verification/evidence pipeline.
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use vitrifi::{
    compiler,
    derived_model::{ResourceEffect, SourcePolicy},
    targets,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trace {
    version: u32,
    #[serde(default, deserialize_with = "capture")]
    capture: Option<Capture>,
    invocations: Vec<Invocation>,
}

// Missing is allowed for legacy captures; explicit null is not.
fn capture<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Capture>, D::Error> {
    Capture::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    state: State,
    targets: Vec<Input>,
    sources: Vec<Input>,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Complete,
    Incomplete,
    Failed,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    path: String,
    sha256: String,
}

fn manifest(inputs: &[Input]) -> Result<BTreeMap<&str, &str>, String> {
    let mut files = BTreeMap::new();
    for input in inputs {
        let path = input.path.as_str();
        if path.contains(['\\', ':', '\0'])
            || path.split('/').any(|part| matches!(part, "" | "." | ".."))
            || input.sha256.len() != 64
            || !input
                .sha256
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            || files.insert(path, input.sha256.as_str()).is_some()
        {
            return Err(format!("Invalid or duplicate trace identity: {path}"));
        }
    }
    Ok(files)
}

fn check_identity(
    root: &Path,
    set: &targets::TargetSet,
    capture: &Capture,
    gaps: &mut Vec<String>,
    stale: &mut Vec<String>,
) -> Result<(), String> {
    let targets = manifest(&capture.targets)?;
    let sources = manifest(&capture.sources)?;
    let mut expected_sources = BTreeSet::new();
    for feature in &set.features {
        if feature.language == "java" {
            gaps.push(format!(
                "{}: Java class-to-file identity unsupported",
                feature.name
            ));
        } else {
            expected_sources.extend(feature.covers.iter().map(String::as_str));
        }
    }
    for (path, digest) in &set.inputs {
        match targets.get(path.as_str()) {
            None => gaps.push(format!("Missing target identity: {path}")),
            Some(hash) if *hash != digest => stale.push(format!("Target changed: {path}")),
            _ => (),
        }
    }
    for path in targets.keys() {
        if !set.inputs.contains_key(*path) {
            stale.push(format!("Unselected target: {path}"));
        }
    }
    // Only read paths declared by the selected targets, never arbitrary producer paths.
    for path in &expected_sources {
        let Some(hash) = sources.get(path) else {
            gaps.push(format!("Missing source identity: {path}"));
            continue;
        };
        if !root.join(path).is_file()
            || !compiler::read_inside(root, path)
                .is_ok_and(|text| compiler::hash_bytes(text.as_bytes()) == *hash)
        {
            stale.push(format!("Source changed or unavailable: {path}"));
        }
    }
    for path in sources.keys() {
        if !expected_sources.contains(path) {
            stale.push(format!("Unselected source: {path}"));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Invocation {
    feature: String,
    operation: String,
    outcome: Outcome,
    complete: bool,
    effects: Vec<Attempt>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    action: String,
    resource: String,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Success,
    Error,
    Rejection,
    Unknown,
}

fn policy_rule(policy: &SourcePolicy) -> (&ResourceEffect, &str, &[Outcome]) {
    use Outcome::*;
    match policy {
        SourcePolicy::Forbid { effect } => {
            (effect, "forbid", &[Success, Error, Rejection, Unknown])
        }
        SourcePolicy::NoEffectOnError { effect } => {
            (effect, "no_effect_on_error", &[Error, Rejection])
        }
        SourcePolicy::NoEffectOnRejection { effect } => {
            (effect, "no_effect_on_rejection", &[Rejection])
        }
    }
}

pub fn run(
    root: &Path,
    entry: Option<&Path>,
    targets: &[PathBuf],
    json: bool,
) -> Result<u8, String> {
    let path = entry.ok_or("trace requires a JSON file")?;
    if targets.is_empty() {
        return Err("trace requires an explicit --target FILE".into());
    }
    let full = root.join(path);
    let relative = full
        .strip_prefix(root)
        .map_err(|_| "Trace must be inside --root")?;
    let source = compiler::read_inside(root, &compiler::slash(relative))?;
    let trace: Trace = serde_json::from_str(&source).map_err(|e| format!("Invalid trace: {e}"))?;
    match (trace.version, &trace.capture) {
        (1, None) | (2, Some(_)) => (),
        (1, _) => return Err("Version 1 does not allow capture metadata".into()),
        (2, _) => return Err("Version 2 requires capture metadata".into()),
        _ => return Err(format!("Unsupported trace version {}", trace.version)),
    }
    let set = targets::load(root, targets)?;
    if let Some(d) = set.diagnostics.first() {
        return Err(format!(
            "{}:{} {}: {}",
            d.location.path, d.location.line, d.code, d.message
        ));
    }
    let mut operations = BTreeMap::new();
    for feature in &set.features {
        for op in &feature.operations {
            operations.insert(
                (feature.name.as_str(), op.name.as_str()),
                (op, BTreeSet::new()),
            );
        }
    }
    let mut violations = Vec::new();
    let mut gaps = Vec::new();
    let mut stale = Vec::new();
    if let Some(capture) = &trace.capture {
        check_identity(root, &set, capture, &mut gaps, &mut stale)?;
        match capture.state {
            State::Failed => violations.push("Producer reported capture failure".into()),
            State::Incomplete => gaps.push("Producer reported incomplete capture".into()),
            State::Complete => (),
        }
    }
    if trace.invocations.is_empty() {
        gaps.push("Trace contains no invocations".into());
    }
    for (index, call) in trace.invocations.iter().enumerate() {
        let key = (call.feature.as_str(), call.operation.as_str());
        let label = format!("invocation {} {}.{}", index + 1, key.0, key.1);
        let Some((op, seen)) = operations.get_mut(&key) else {
            violations.push(format!("{label}: not declared by the selected targets"));
            continue;
        };
        if call.complete && call.outcome != Outcome::Unknown {
            seen.insert(call.outcome);
        } else {
            gaps.push(format!("{label}: incomplete capture or unknown outcome"));
        }
        for (position, attempt) in call.effects.iter().enumerate() {
            let effect = ResourceEffect {
                action: attempt.action.clone(),
                resource: attempt.resource.clone(),
            };
            let rule = op.policies.iter().find_map(|p| {
                let (blocked, name, outcomes) = policy_rule(p);
                (*blocked == effect && outcomes.contains(&call.outcome)).then_some(name)
            });
            if let Some(reason) = rule
                .or_else(|| (!op.effects.contains(&effect)).then_some("outside permitted effects"))
            {
                violations.push(format!(
                    "invocation {} effect {}: {} {} violates {reason}",
                    index + 1,
                    position + 1,
                    effect.action,
                    effect.resource
                ));
            }
        }
    }
    for ((feature, name), (op, seen)) in operations {
        if seen.is_empty() {
            gaps.push(format!("{feature}.{name}: no complete invocation"));
        }
        for policy in &op.policies {
            let (effect, rule, outcomes) = policy_rule(policy);
            if !outcomes.iter().any(|o| seen.contains(o)) {
                gaps.push(format!(
                    "{feature}.{name}: missing outcome for {rule} {} {}",
                    effect.action, effect.resource
                ));
            }
        }
    }
    let status = if !violations.is_empty() {
        "failed"
    } else if !stale.is_empty() {
        "stale"
    } else if !gaps.is_empty() {
        "incomplete"
    } else {
        "observed"
    };
    let scope = if trace.version == 1 {
        "Untrusted observations only; legacy trace without source or target identity. Not proof or trusted evidence."
    } else {
        "Untrusted observations only; file digests do not attest execution, instrumentation or unobserved paths. Not proof or trusted evidence."
    };
    if json {
        println!(
            "{}",
            json!({
                "status": status,
                "scope": scope,
                "version": trace.version,
                "capture_state": trace.capture.as_ref().map(|c| &c.state),
                "stale": stale,
                "trusted": false,
                "target_revision": set.revision,
                "trace_digest": compiler::hash_bytes(source.as_bytes()),
                "invocations": trace.invocations.len(),
                "violations": violations,
                "gaps": gaps
            })
        );
    } else {
        println!(
            "Trace {status}: {} invocation(s). {scope}",
            trace.invocations.len()
        );
        for message in violations.iter().chain(&stale).chain(&gaps) {
            println!("- {message}");
        }
    }
    Ok(u8::from(status != "observed"))
}
