//! Syntactic adapters for file-scoped architecture targets. No host code runs.
mod signature;
pub use signature::signature;

use crate::{
    compiler, derived,
    derived_model::*,
    effects, host, java,
    model::{HostFile, HostSymbol},
    target::TargetFeature,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub fn is_native(targets: &[TargetFeature]) -> bool {
    targets.iter().any(|t| t.language != "java")
}

// Conservatively inventory declarations, not runtime exports. Dynamic exports,
// inherited methods and generated API are outside a syntax adapter's scope.
fn entry(file: &HostFile, symbol: &HostSymbol) -> bool {
    let name = symbol.name.rsplit('.').next().unwrap();
    let header = symbol.signature.as_str();
    match file.language.as_str() {
        "python" => !name.starts_with('_'),
        "go" => name.starts_with(char::is_uppercase),
        "rust" => header.starts_with("pub "),
        "c" | "cpp" => !header.starts_with("static "),
        _ => {
            !name.starts_with('#')
                && !header
                    .split_whitespace()
                    .any(|word| matches!(word, "private" | "protected"))
        }
    }
}

fn source_paths(root: &Path, targets: &[TargetFeature]) -> Result<Vec<String>, String> {
    let mut languages: BTreeSet<_> = targets.iter().map(|t| t.language.as_str()).collect();
    languages.remove("java");
    for (a, b) in [("javascript", "typescript"), ("c", "cpp")] {
        if languages.contains(a) || languages.contains(b) {
            languages.extend([a, b]);
        }
    }
    Ok(compiler::repository_files(root)?
        .into_iter()
        .filter(|path| {
            (path == "go.mod" && languages.contains("go"))
                || host::language_for(path).is_some_and(|language| languages.contains(language))
        })
        .collect())
}

pub fn analyze(
    root: &Path,
    targets: &[TargetFeature],
    options: &java::Options,
) -> Result<java::Analysis, String> {
    if !is_native(targets) {
        return java::analyze(root, options);
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let paths = source_paths(&root, targets)?;
    let sources = paths
        .iter()
        .map(|path| Ok((path.clone(), compiler::read_inside(&root, path)?)))
        .collect::<Result<SourceFiles, String>>()?;
    let mut inputs: BTreeMap<_, _> = sources
        .iter()
        .map(|(path, source)| (path.clone(), compiler::hash_bytes(source.as_bytes())))
        .collect();
    let mut facts = native_facts(&sources, targets);
    let mut scope = vec![
        "Native syntax inventory and unique lexical call candidates only; not compiler attribution, runtime dispatch, or a proof of purity.".into(),
        "Native roots come from file coverage. Effect identities come from literal source arguments, not target permission lists. Unmodeled calls are gaps.".into(),
    ];
    let mut identity = inputs.clone();
    if targets.iter().any(|t| t.language == "java") {
        let java = java::analyze(&root, options)?;
        identity.insert("java:revision".into(), java.revision);
        inputs.extend(java.inputs);
        scope.extend(java.scope);
        facts
            .operations
            .extend(java.program.operations.into_values().map(|o| o.source));
        facts.diagnostics.extend(
            java.program
                .diagnostics
                .into_iter()
                .filter(|d| d.code != "FORBIDDEN_EFFECT"),
        );
        facts.inventory = facts
            .inventory
            .zip(java.program.inventory)
            .map(|(mut native, java)| {
                native.version = java.version;
                native.classes.extend(java.classes);
                native.resources.extend(java.resources);
                native
            });
    }
    if !java::inputs_current(&root, &inputs) || paths != source_paths(&root, targets)? {
        return Err("Source selection changed during analysis; retry".into());
    }
    Ok(java::Analysis {
        program: derived::build(facts),
        revision: compiler::content_digest(&identity),
        inputs,
        scope,
        selection: None,
    })
}

fn native_facts(sources: &SourceFiles, targets: &[TargetFeature]) -> SourceAnalysis {
    let files: Vec<_> = sources
        .iter()
        .filter(|(p, _)| p.as_str() != "go.mod")
        .map(|(p, s)| host::analyze(p, s))
        .collect();
    let mut resolver = host::ImportResolver::new(&files);
    if let Some(manifest) = sources.get("go.mod") {
        resolver.set_go_module(manifest);
    }
    let ids: BTreeSet<_> = files
        .iter()
        .flat_map(|file| {
            file.symbols
                .iter()
                .filter(|s| s.callable)
                .map(|s| format!("{}::{}", file.path, s.name))
        })
        .collect();
    let mut facts = SourceAnalysis::default();
    let mut classes = Vec::new();
    for file in &files {
        let target = targets
            .iter()
            .find(|t| t.language == file.language && t.covers.contains(&file.path));
        let imports: BTreeSet<_> = file
            .imports
            .iter()
            .flat_map(|i| resolver.resolve(file, i))
            .collect();
        let grammar = if file.path.ends_with(".tsx") {
            "tsx"
        } else {
            &file.language
        };
        let effects = effects::analyze(grammar, &sources[&file.path]);
        facts.diagnostics.extend(file.diagnostics.clone());
        let mut class = SourceClass {
            name: file.path.clone(),
            path: file.path.clone(),
            public_methods: vec![],
            unsupported_api: vec![],
        };
        for symbol in file.symbols.iter().filter(|s| s.callable) {
            let id = format!("{}::{}", file.path, symbol.name);
            let feature = if entry(file, symbol) {
                class.public_methods.push(id.clone());
                target.map(|t| FeatureMarker {
                    name: t.name.clone(),
                    purpose: t.purpose.clone(),
                })
            } else {
                None
            };
            let (parameters, returns) = signature(&file.language, &symbol.signature);
            let mut operation = SourceOperation {
                id,
                path: file.path.clone(),
                symbol: symbol.name.clone(),
                language: file.language.clone(),
                line: symbol.line,
                signature: symbol.signature.clone(),
                parameters,
                returns,
                feature,
                calls: vec![],
                direct_effects: vec![],
                policies: vec![],
            };
            let mut modeled = BTreeSet::new();
            for effect in effects.iter().filter(|e| {
                (symbol.line..=symbol.end_line).contains(&e.line)
                    && (symbol.calls.contains(&e.call) || e.call.ends_with('!'))
            }) {
                modeled.insert(&effect.call);
                let known = effect
                    .resource
                    .as_ref()
                    .filter(|_| !effect.operation.ends_with(".unknown"));
                if let Some(resource) = known {
                    operation.direct_effects.push(ResourceEffect {
                        action: effect.operation.clone(),
                        resource: resource.clone(),
                    });
                }
                operation.calls.push(SourceCall {
                    expression: effect.call.clone(),
                    line: effect.line,
                    column: 1,
                    target: None,
                    source_owner: None,
                    resolution: if known.is_some() {
                        CallResolution::Intrinsic
                    } else {
                        CallResolution::Unknown
                    },
                    reason: format!(
                        "Syntactic {} site; requires a known operation and literal resource",
                        effect.operation
                    ),
                });
            }
            for call in &symbol.calls {
                let candidates = candidates(file, symbol, call, &imports, &ids);
                if modeled.contains(call) && candidates.is_empty() {
                    continue;
                }
                let (resolution, target, reason) = if candidates.len() == 1 {
                    (
                        CallResolution::Resolved,
                        candidates.into_iter().next(),
                        "Unique lexical source candidate; runtime dispatch is not established",
                    )
                } else {
                    (
                        CallResolution::Unknown,
                        None,
                        "No unique lexical source candidate or modeled effect",
                    )
                };
                operation.calls.push(SourceCall {
                    expression: call.clone(),
                    line: symbol.line,
                    column: 1,
                    target,
                    source_owner: None,
                    resolution,
                    reason: reason.into(),
                });
            }
            facts.operations.push(operation);
        }
        classes.push(class);
    }
    facts.inventory = Some(SourceInventory {
        version: 2,
        classes,
        resources: vec![],
    });
    facts
}

fn candidates(
    file: &HostFile,
    symbol: &HostSymbol,
    call: &str,
    imports: &BTreeSet<String>,
    ids: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let name = call.replace("::", ".").replace("->", ".");
    let mut consider = |path: &str, name: &str| {
        let id = format!("{path}::{name}");
        if ids.contains(&id) {
            result.insert(id);
        }
    };
    consider(&file.path, &name);
    if let Some((scope, _)) = symbol.name.rsplit_once('.') {
        let method = name
            .strip_prefix("self.")
            .or_else(|| name.strip_prefix("this."))
            .or_else(|| name.strip_prefix("$this."))
            .unwrap_or(&name);
        consider(&file.path, &format!("{scope}.{method}"));
    }
    for path in imports {
        consider(path, &name);
        if let Some((module, member)) = name.split_once('.') {
            if Path::new(path).file_stem().and_then(|s| s.to_str()) == Some(module) {
                consider(path, member);
            }
        }
    }
    result
}
