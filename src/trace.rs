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
    invocations: Vec<Invocation>,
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
    if trace.version != 1 {
        return Err(format!("Unsupported trace version {}", trace.version));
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
    } else if !gaps.is_empty() {
        "incomplete"
    } else {
        "observed"
    };
    let scope = "Untrusted observations only; instrumentation, source identity and unobserved paths are not verified. Not proof or trusted evidence.";
    if json {
        println!(
            "{}",
            json!({
                "status": status,
                "scope": scope,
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
        for message in violations.iter().chain(&gaps) {
            println!("- {message}");
        }
    }
    Ok(u8::from(status != "observed"))
}
