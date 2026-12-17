//! Read-only architecture index shared by the CLI, workbench and editor tools.
mod assurance;
mod features;
mod render;

use features::Inventory;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use vitrifi::{
    compiler, derived,
    model::{Diagnostic, Edge},
    targets, workflows,
};

#[derive(Default, Serialize)]
struct Feature {
    kind: &'static str,
    name: String,
    path: String,
    purpose: String,
    operations: Vec<Value>,
    resources: Vec<Value>,
    boundaries: Vec<Value>,
    requirements: Vec<Value>,
    checks: Vec<Value>,
    types: Vec<Value>,
    #[serde(flatten)]
    details: Value,
}

#[derive(Eq, PartialEq, Ord, PartialOrd, Serialize)]
struct Ownership {
    path: String,
    feature: String,
    contract: String,
    via: String,
}

#[derive(Eq, PartialEq, Ord, PartialOrd, Serialize)]
struct Finding {
    path: String,
    code: &'static str,
    message: String,
}

#[derive(Default, Serialize)]
struct Workspace {
    schema: &'static str,
    status: &'static str,
    entry: Option<String>,
    features: Vec<Feature>,
    edges: Vec<Edge>,
    ownership: BTreeSet<Ownership>,
    decisions: Vec<Value>,
    evidence: Vec<Value>,
    assurance: Vec<Value>,
    claims: Vec<Value>,
    diagnostics: Vec<Diagnostic>,
    risks: BTreeSet<Finding>,
    unknowns: BTreeSet<Finding>,
    limitations: BTreeSet<String>,
    generated: Vec<String>,
}

impl Workspace {
    fn own(&mut self, f: &Feature, path: &str, via: &str) {
        self.ownership.insert(Ownership {
            path: path.into(),
            feature: f.name.clone(),
            contract: f.path.clone(),
            via: via.into(),
        });
    }

    fn unknown(&mut self, path: &str, code: &'static str, message: &str) {
        self.unknowns.insert(Finding {
            path: path.into(),
            code,
            message: message.into(),
        });
    }

    fn load(&mut self, root: &Path, files: &[String]) -> Result<(), String> {
        let mut modules = vec![];
        let mut target_files = vec![];
        let mut workflow_files = vec![];
        for path in files.iter().filter(|p| p.ends_with(".vitrifi")) {
            if path.ends_with(".target.vitrifi") {
                target_files.push(PathBuf::from(path));
            } else if path.ends_with(".workflow.vitrifi") {
                workflow_files.push(PathBuf::from(path));
            } else if !path.ends_with(".decision.vitrifi") {
                if compiler::read_inside(root, path)
                    .is_ok_and(|s| s.starts_with(derived::GENERATED_MARKER))
                {
                    self.generated.push(path.clone());
                } else {
                    modules.push(path);
                }
            }
        }
        let sources = Inventory::load(
            root,
            files,
            !target_files.is_empty() || !workflow_files.is_empty(),
            self,
        );
        if !modules.is_empty() {
            // Generated snapshots use Java overload identities, not authored bindings.
            // In mixed trees compile authored import closures without those snapshots.
            let mixed = !self.generated.is_empty();
            let mut seen = BTreeSet::new();
            for path in modules {
                if seen.contains(path) {
                    continue;
                }
                let program = compiler::compile(root, mixed.then(|| Path::new(path)))?;
                for module in program.modules {
                    if seen.insert(module.path.clone()) {
                        self.authored(module, &sources);
                    }
                }
                self.edges.extend(program.edges);
                self.diagnostics.extend(program.diagnostics);
                self.limitations.extend(program.limitations);
                if !mixed {
                    break;
                }
            }
            if mixed {
                self.unknown(
                    ".", "SEPARATE_CLOSURES",
                    "Authored import closures compiled separately; cross-closure conflicts not checked",
                );
            }
        }
        if !target_files.is_empty() {
            let set = targets::load(root, &target_files)?;
            self.diagnostics.extend(set.diagnostics);
            for target in set.features {
                self.target(target, &sources);
            }
        }
        if !workflow_files.is_empty() {
            let set = workflows::load(root, &workflow_files)?;
            self.diagnostics.extend(set.diagnostics);
            for workflow in set.features {
                self.workflow(workflow, &sources);
            }
        }
        match crate::decisions::list(root) {
            Ok(decisions) => {
                self.decisions = serde_json::from_value(decisions).map_err(|e| e.to_string())?
            }
            Err(message) => self.diagnostics.push(Diagnostic {
                code: "INVALID_DECISION".into(),
                message,
                location: compiler::location("."),
            }),
        }
        let owned: BTreeSet<_> = self.ownership.iter().map(|o| o.path.clone()).collect();
        for path in sources.paths().filter(|p| !owned.contains(*p)) {
            self.unknown(
                path,
                "UNOWNED_SOURCE",
                "No authored binding, boundary, target or workflow claims this file",
            );
        }
        self.features.sort_by(|a, b| a.path.cmp(&b.path));
        self.edges.sort_by(|a, b| {
            (
                &a.location.path,
                a.location.line,
                a.location.column,
                &a.from,
                &a.to,
                &a.relation,
            )
                .cmp(&(
                    &b.location.path,
                    b.location.line,
                    b.location.column,
                    &b.from,
                    &b.to,
                    &b.relation,
                ))
        });
        self.edges.dedup();
        self.diagnostics.sort_by(|a, b| {
            (
                &a.location.path,
                a.location.line,
                a.location.column,
                &a.code,
                &a.message,
            )
                .cmp(&(
                    &b.location.path,
                    b.location.line,
                    b.location.column,
                    &b.code,
                    &b.message,
                ))
        });
        self.diagnostics.dedup();
        Ok(())
    }

    fn select(&mut self, entry: String) {
        let mut paths: BTreeSet<_> = self
            .ownership
            .iter()
            .filter(|o| o.path == entry)
            .map(|o| o.contract.clone())
            .collect();
        paths.insert(entry.clone());
        let authored: BTreeSet<_> = self
            .features
            .iter()
            .filter(|f| f.kind == "authored")
            .map(|f| f.path.clone())
            .collect();
        self.features.retain(|f| paths.contains(&f.path));
        self.ownership
            .retain(|o| paths.contains(&o.contract) && (o.path == entry || o.contract == entry));
        paths.extend(self.ownership.iter().map(|o| o.path.clone()));
        // Incoming authored references (notably covers) can live in other modules.
        // Target and workflow names alone do not identify the declaring contract.
        let declarations: BTreeSet<_> = self
            .edges
            .iter()
            .filter(|e| e.relation == "owns" && paths.contains(&e.location.path))
            .map(|e| e.to.clone())
            .collect();
        self.edges.retain(|e| {
            paths.contains(&e.location.path)
                || (e.relation == "imports" && e.to == entry)
                || (authored.contains(&e.location.path) && declarations.contains(&e.to))
        });
        let names: BTreeSet<_> = self.features.iter().map(|f| f.name.as_str()).collect();
        self.decisions.retain(|d| {
            d["path"] == entry
                || d["feature"].as_str().is_some_and(|n| names.contains(n))
                || d["paths"].as_array().is_some_and(|a| {
                    a.iter()
                        .any(|p| p.as_str().is_some_and(|s| paths.contains(s)))
                })
        });
        self.generated.retain(|p| p == &entry);
        self.unknowns
            .retain(|u| paths.contains(&u.path) || u.path == ".");
        self.diagnostics
            .retain(|d| paths.contains(&d.location.path) || d.location.path == ".");
        if self.features.is_empty() {
            self.unknown(
                &entry,
                "NO_CONTRACT",
                "No owning architecture contract found",
            );
        }
        self.entry = Some(entry);
    }
}

pub fn snapshot(root: &Path, entry: Option<&Path>) -> Result<Value, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() {
        return Err("--root must be a directory".into());
    }
    let files = compiler::repository_files(&root)?;
    let entry = entry
        .map(|path| {
            let absolute = root.join(path);
            let relative = absolute
                .strip_prefix(&root)
                .map_err(|_| "contract file must be inside --root")?;
            let path = compiler::slash(relative);
            if !files.contains(&path) {
                return Err(format!("Not a discovered repository file: {path}"));
            }
            Ok(path)
        })
        .transpose()?;
    let mut workspace = Workspace {
        schema: "vitrifi.workspace/v1",
        ..Workspace::default()
    };
    workspace.load(&root, &files)?;
    if let Some(path) = entry {
        workspace.select(path);
    } else if workspace.features.is_empty() {
        workspace.unknown(".", "NO_CONTRACT", "No authored architecture found");
    }
    workspace.assess(&root);
    let mut report = json!(workspace);
    report["ladder"] = crate::assurance::ladder(&root, &files, &report);
    Ok(report)
}

pub fn run(command: &str, root: &Path, entry: Option<&Path>, json: bool) -> Result<u8, String> {
    match (command, entry) {
        ("contract", None) => return Err("contract requires a repository file".into()),
        ("contract", Some(_)) | ("map" | "vet" | "assurance", None) => (),
        _ => return Err(format!("{command} does not accept a file")),
    }
    let report = snapshot(root, entry)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        render::print(command, &report);
    }
    Ok(u8::from(report["status"] == "failed"))
}
