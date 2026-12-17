use super::{Feature, Workspace};
use globset::Glob;
use serde_json::json;
use std::{collections::BTreeMap, path::Path};
use vitrifi::{
    compiler::{read_inside, relative_path},
    derived_model::ResourceEffect,
    host,
    model::{DeclBody, Edge, Location, Module},
    target::TargetFeature,
    workflow::{Statement, Workflow},
};

impl Feature {
    fn new(kind: &'static str, name: &str, path: &str, purpose: &str) -> Self {
        Self {
            kind,
            name: name.into(),
            path: path.into(),
            purpose: purpose.into(),
            ..Self::default()
        }
    }

    fn link(
        &self,
        from: &str,
        relation: &str,
        to: &str,
        location: &Location,
        edges: &mut Vec<Edge>,
    ) {
        edges.push(Edge {
            from: format!("{}::{from}", self.name),
            to: if relation == "binds" {
                to.into()
            } else {
                format!("{}::{to}", self.name)
            },
            relation: relation.into(),
            provenance: format!("{} declaration", self.kind),
            location: location.clone(),
        });
    }

    fn effects(&self, op: &str, effects: &[ResourceEffect], at: &Location, edges: &mut Vec<Edge>) {
        for effect in effects {
            self.link(op, &effect.action, &effect.resource, at, edges);
        }
    }

    fn calls(&self, op: &str, body: &[Statement], edges: &mut Vec<Edge>) {
        for statement in body {
            match statement {
                Statement::Let { call, location, .. } | Statement::Do { call, location } => {
                    self.link(op, "calls", &call.action, location, edges)
                }
                Statement::If { yes, no, .. } => {
                    self.calls(op, yes, edges);
                    self.calls(op, no, edges);
                }
                _ => (),
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Inventory {
    files: BTreeMap<String, &'static str>,
    java_classes: BTreeMap<String, Vec<String>>,
}

impl Inventory {
    pub fn load(root: &Path, paths: &[String], java: bool, workspace: &mut Workspace) -> Self {
        let mut inventory = Self::default();
        for path in paths {
            let Some(language) = host::language_for(path) else {
                continue;
            };
            inventory.files.insert(path.clone(), language);
            if !java || language != "java" {
                continue;
            }
            let Ok(source) = read_inside(root, path) else {
                workspace.unknown(
                    path,
                    "JAVA_OWNERSHIP",
                    "Cannot read Java source for class ownership",
                );
                continue;
            };
            let file = host::analyze(path, &source);
            if !file.diagnostics.is_empty() {
                workspace.unknown(
                    path,
                    "JAVA_OWNERSHIP",
                    "Could not reliably identify declared Java classes",
                );
                continue;
            }
            let prefix = file.package.map(|p| format!("{p}.")).unwrap_or_default();
            for symbol in file.symbols {
                if !symbol.name.contains(['.', '~']) {
                    inventory
                        .java_classes
                        .entry(format!("{prefix}{}", symbol.name))
                        .or_default()
                        .push(path.clone());
                }
            }
        }
        inventory
    }

    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.files.keys()
    }

    fn claim(
        &self,
        workspace: &mut Workspace,
        feature: &Feature,
        language: &str,
        pattern: &str,
        via: &str,
    ) {
        let Ok(glob) = Glob::new(pattern) else {
            return;
        };
        let matcher = glob.compile_matcher();
        if language == "java" {
            for (class, paths) in &self.java_classes {
                if matcher.is_match(class) {
                    for path in paths {
                        workspace.own(feature, path, via);
                    }
                }
            }
        } else {
            for (path, lang) in &self.files {
                if (language.is_empty() || language == *lang) && matcher.is_match(path) {
                    workspace.own(feature, path, via);
                }
            }
        }
    }
}

impl Workspace {
    pub(super) fn authored(&mut self, module: Module, sources: &Inventory) {
        let mut feature = Feature::new("authored", &module.name, &module.path, &module.purpose);
        feature.details = json!({"imports":module.imports,"questions":module.questions});
        for decl in module.declarations {
            let mut item = json!(decl.body);
            item["name"] = json!(decl.name);
            item["location"] = json!(decl.location);
            item["public"] = json!(decl.public);
            match decl.body {
                DeclBody::Operation { binding, .. } => {
                    item["language"] = json!(binding.language);
                    if let Ok(path) = relative_path(&module.path, &binding.path) {
                        self.own(&feature, &path, &format!("binding:{}", decl.name));
                    }
                    feature.operations.push(item);
                }
                DeclBody::Boundary { paths, .. } => {
                    for pattern in paths {
                        if let Ok(pattern) = relative_path(&module.path, &pattern) {
                            sources.claim(
                                self,
                                &feature,
                                "",
                                &pattern,
                                &format!("boundary:{}", decl.name),
                            );
                        }
                    }
                    feature.boundaries.push(item);
                }
                DeclBody::Requirement { .. } => feature.requirements.push(item),
                DeclBody::Resource => feature.resources.push(item),
                DeclBody::Check { .. } => {
                    item.as_object_mut().unwrap().remove("command");
                    feature.checks.push(item);
                }
                DeclBody::Type => feature.types.push(item),
            }
        }
        self.features.push(feature);
    }

    pub(super) fn target(&mut self, target: TargetFeature, sources: &Inventory) {
        let mut feature = Feature::new("target", &target.name, &target.path, &target.purpose);
        let language = &target.language;
        for pattern in &target.covers {
            sources.claim(self, &feature, language, pattern, "cover");
        }
        for boundary in &target.boundaries {
            for pattern in &boundary.classes {
                sources.claim(
                    self,
                    &feature,
                    language,
                    pattern,
                    &format!("boundary:{}", boundary.name),
                );
            }
        }
        for op in &target.operations {
            if language == "java" {
                if let Some((class, _)) = op
                    .binding
                    .split('(')
                    .next()
                    .unwrap_or_default()
                    .rsplit_once('.')
                {
                    sources.claim(
                        self,
                        &feature,
                        language,
                        class,
                        &format!("binding:{}", op.name),
                    );
                }
            } else if let Some((path, _)) = op.binding.split_once("::") {
                self.own(&feature, path, &format!("binding:{}", op.name));
            }
            feature.link(
                &op.name,
                "binds",
                &op.binding,
                &op.location,
                &mut self.edges,
            );
            feature.effects(&op.name, &op.effects, &op.location, &mut self.edges);
            for boundary in &op.dependencies {
                feature.link(&op.name, "allows", boundary, &op.location, &mut self.edges);
            }
        }
        let coverage: Vec<_> = target
            .covers
            .iter()
            .map(|unit| json!({"language":language,"unit":unit}))
            .collect();
        feature.details = json!({"language":language,"covers":target.covers,"coverage":coverage});
        feature.operations = target
            .operations
            .iter()
            .map(|v| {
                let mut op = json!(v);
                op["language"] = json!(language);
                op
            })
            .collect();
        feature.boundaries = target.boundaries.iter().map(|v| json!(v)).collect();
        feature.resources = target.resources.iter().map(|v| json!(v)).collect();
        self.features.push(feature);
    }

    pub(super) fn workflow(&mut self, workflow: Workflow, sources: &Inventory) {
        let mut feature = Feature::new(
            "workflow",
            &workflow.feature,
            &workflow.path,
            &workflow.purpose,
        );
        sources.claim(self, &feature, "java", &workflow.emit, "emit");
        sources.claim(self, &feature, "java", &workflow.actions, "actions");
        for op in &workflow.operations {
            feature.calls(&op.name, &op.body, &mut self.edges);
            feature.effects(&op.name, &op.effects, &op.location, &mut self.edges);
        }
        for leaf in &workflow.leaves {
            feature.link(
                &leaf.name,
                "binds",
                &leaf.binding,
                &leaf.location,
                &mut self.edges,
            );
            feature.effects(&leaf.name, &leaf.effects, &leaf.location, &mut self.edges);
        }
        feature.operations = workflow
            .operations
            .iter()
            .map(|v| {
                let mut op = json!(v);
                op["language"] = json!("java");
                op
            })
            .collect();
        feature.resources = workflow.resources.iter().map(|v| json!(v)).collect();
        feature.details =
            json!({"emit":workflow.emit,"actions":workflow.actions,"leaves":workflow.leaves});
        self.features.push(feature);
    }
}
