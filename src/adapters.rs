//! Syntactic adapters for file-scoped architecture targets. No host code runs.
pub(crate) mod cpp;
mod go;
pub(crate) mod managed;
mod python;
mod rust;
mod signature;
mod typescript;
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

#[derive(Default)]
struct Index<'a> {
    trees: BTreeMap<&'a str, tree_sitter::Tree>,
    python: BTreeMap<&'a str, python::Module>,
    scripts: BTreeMap<&'a str, typescript::Module<'a>>,
}

struct Resolve<'a> {
    index: &'a Index<'a>,
    resolver: &'a host::ImportResolver,
    file: &'a HostFile,
    symbol: &'a HostSymbol,
    call: &'a str,
    point: tree_sitter::Point,
    source: &'a str,
    sources: &'a SourceFiles,
    files: &'a [HostFile],
    imports: &'a BTreeSet<String>,
    ids: &'a BTreeSet<String>,
}

impl Resolve<'_> {
    fn candidates(&self) -> BTreeSet<String> {
        let resolved = match self.file.language.as_str() {
            "python" => python::resolve(self),
            "typescript" | "javascript" => typescript::resolve(self),
            "go" => go::resolve(self),
            "rust" => rust::resolve(self),
            "c" | "cpp" => cpp::resolve(self),
            "csharp" | "kotlin" => managed::resolve(self),
            _ => None,
        };
        resolved.unwrap_or_else(|| {
            candidates(self.file, self.symbol, self.call, self.imports, self.ids)
        })
    }
}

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
    let mut index = Index::default();
    let files: Vec<_> = sources
        .iter()
        .filter(|(p, _)| p.as_str() != "go.mod")
        .map(|(p, s)| {
            let mut parsed = None;
            let file = host::analyze_with_tree(p, s, &mut parsed);
            if let Some(tree) = parsed {
                match file.language.as_str() {
                    "python" => {
                        if let Some(module) = python::parse(&tree, s) {
                            index.python.insert(p, module);
                        }
                    }
                    "javascript" | "typescript" => {
                        index
                            .scripts
                            .insert(p, typescript::Module::read(tree.root_node(), s));
                        index.trees.insert(p, tree);
                    }
                    "go" | "rust" | "csharp" | "kotlin" | "c" | "cpp" => {
                        index.trees.insert(p, tree);
                    }
                    _ => (),
                }
            }
            file
        })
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
        let effects: BTreeMap<_, _> = effects::analyze(grammar, &sources[&file.path])
            .into_iter()
            .map(|e| ((e.line, e.column), e))
            .collect();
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
            // Match by the AST call position, not by an enclosing line range:
            // nested and same-line declarations can use the same API.
            for (call, &(line, column)) in symbol.calls.iter().zip(&symbol.call_sites) {
                let ctx = Resolve {
                    index: &index,
                    resolver: &resolver,
                    file,
                    symbol,
                    call,
                    point: tree_sitter::Point::new(line - 1, column - 1),
                    source: &sources[&file.path],
                    sources,
                    files: &files,
                    imports: &imports,
                    ids: &ids,
                };
                let site = effects.get(&(line, column));
                // Chained calls start at the same byte. Only the actual modeled
                // callee is intrinsic, not an arbitrary outer call on its result.
                let effect = site.filter(|e| {
                    e.call == *call || call.strip_prefix("await ") == Some(e.call.as_str())
                });
                if let Some(effect) = effect {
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
                        column,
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
                let candidates = ctx.candidates();
                let kotlin_file_constructor = file.language == "kotlin"
                    && site.is_some_and(|e| {
                        e.call
                            .strip_prefix(call)
                            .is_some_and(|s| s.starts_with('('))
                            && e.operation.starts_with("fs.")
                    });
                let shadowed = effect.is_some()
                    && !call.contains('.')
                    && match file.language.as_str() {
                        "python" => python::shadowed_builtin(&ctx),
                        "javascript" | "typescript" => typescript::shadowed_builtin(&ctx),
                        _ => false,
                    };
                if !shadowed
                    && (effect.is_some() || kotlin_file_constructor)
                    && candidates.is_empty()
                {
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
                    line,
                    column,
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
