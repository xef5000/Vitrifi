use super::{
    buffers::{self, Workspace},
    tokens::{self, Point, Tokens},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fmt::Write};
use vitrifi::{
    compiler, host,
    model::{DeclBody, Declaration, Module, TypeExpr},
    parser, target,
};

fn unique<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

struct Hit {
    feature: String,
    name: String,
    detail: String,
    path: String,
    range: Value,
    binding: Option<(String, String, String)>,
    jump_to_source: bool,
}

impl Hit {
    fn new(path: &str, feature: &str, name: &str, detail: String, range: Value) -> Self {
        Self {
            feature: feature.into(),
            name: name.into(),
            detail,
            path: path.into(),
            range,
            binding: None,
            jump_to_source: false,
        }
    }

    fn why(&mut self, ws: &Workspace) {
        let paths: BTreeSet<_> = compiler::repository_files(ws.root)
            .unwrap_or_default()
            .into_iter()
            .chain(ws.buffers.keys().cloned())
            .filter(|p| p.ends_with(".decision.vitrifi"))
            .collect();
        let qualified = format!("{}::{}", self.feature, self.name);
        for path in paths {
            let Some(record) = decision(ws, &path) else {
                continue;
            };
            let linked = record["paths"].as_array().is_some_and(|paths| {
                paths.iter().any(|p| {
                    p == &self.path || self.binding.as_ref().is_some_and(|(_, file, _)| p == file)
                })
            });
            let explicit = record["symbols"].as_array().is_some_and(|symbols| {
                symbols.iter().any(|s| {
                    s == &qualified
                        || self
                            .binding
                            .as_ref()
                            .is_some_and(|(_, file, symbol)| s == &format!("{file}::{symbol}"))
                })
            });
            if linked || explicit || record["feature"] == self.feature {
                let _ = write!(self.detail, "\n\n{}", rationale(&record));
            }
        }
    }
}

fn decision(ws: &Workspace, path: &str) -> Option<Value> {
    serde_json::to_value(crate::decisions::parse(path, &ws.read(path)?).ok()?).ok()
}

fn rationale(d: &Value) -> String {
    let field = |key: &str| d[key].as_str().unwrap_or_default();
    let mut text = format!(
        "{} [{}] {} ({})\nWhy: {}\nDecision: {}\nConsequences: {}",
        field("id"),
        field("status"),
        field("title"),
        field("path"),
        field("context"),
        field("decision"),
        field("consequences")
    );
    for item in d["tradeoffs"].as_array().into_iter().flatten() {
        let _ = write!(
            text,
            "\nBenefit: {} — cost: {}",
            item["benefit"].as_str().unwrap_or_default(),
            item["cost"].as_str().unwrap_or_default()
        );
    }
    text
}

pub(super) fn lookup(ws: &Workspace, uri: &str, point: Point, hover: bool) -> Option<Value> {
    let path = buffers::relative(ws.root, uri)?;
    if !path.ends_with(".vitrifi") || path.ends_with(".workflow.vitrifi") {
        return None;
    }
    let source = ws.read(&path)?;
    let tokens = Tokens::new(&source);
    let i = tokens.cursor(point)?;
    let mut hit = if path.ends_with(".target.vitrifi") {
        native(&path, &tokens, i)?
    } else if path.ends_with(".decision.vitrifi") {
        if !hover || !tokens.text(i).starts_with('"') {
            return None;
        }
        let detail = rationale(&decision(ws, &path)?);
        return Some(
            json!({"contents":{"kind":"plaintext","value":detail},"range":tokens.range(i)}),
        );
    } else {
        authored(ws, &path, &tokens, i)?
    };
    if hover {
        hit.why(ws);
        return Some(
            json!({"contents":{"kind":"plaintext","value":hit.detail},"range":tokens.range(i)}),
        );
    }
    if hit.jump_to_source {
        let (language, file, symbol) = hit.binding?;
        let range = implementation(ws, &language, &file, &symbol)?;
        return Some(json!({"uri":buffers::uri(ws.root,&file)?,"range":range}));
    }
    Some(json!({"uri":buffers::uri(ws.root,&hit.path)?,"range":hit.range}))
}

fn authored(ws: &Workspace, path: &str, tokens: &Tokens, i: usize) -> Option<Hit> {
    let module = parser::parse("buffer.vitrifi", tokens.source).ok()?;
    if let Some(hit) = feature(path, &module.name, &module.purpose, tokens, i) {
        return Some(hit);
    }
    for decl in &module.declarations {
        let start = tokens.at(&decl.location)?;
        let binding = match &decl.body {
            DeclBody::Operation { binding, .. } => {
                let bind = tokens.at(&binding.location)?;
                (bind..bind + 5).contains(&i)
            }
            _ => false,
        };
        if binding || i == start || i == start + 1 {
            return declaration(
                path,
                &module,
                tokens,
                &decl.name,
                decl.body.kind(),
                false,
                true,
            );
        }
    }
    let (name, kind) = reference(&module, tokens, i)?;
    if let Some((alias, member)) = name.split_once('.') {
        let import = unique(module.imports.iter().filter(|item| item.alias == alias))?;
        let target = compiler::relative_path(path, &import.path).ok()?;
        if !target.ends_with(".vitrifi") {
            return None;
        }
        let text = ws.read(&target)?;
        let other = parser::parse("buffer.vitrifi", &text).ok()?;
        declaration(
            &target,
            &other,
            &Tokens::new(&text),
            member,
            kind,
            true,
            false,
        )
    } else {
        declaration(path, &module, tokens, name, kind, false, false)
    }
}

fn feature(path: &str, name: &str, purpose: &str, tokens: &Tokens, i: usize) -> Option<Hit> {
    let end = tokens.find(0, "{")?;
    let start = end.checked_sub(name.split('.').count() * 2)?;
    (start..end).contains(&i).then(|| {
        Hit::new(
            path,
            name,
            "",
            format!("feature {name}\n{purpose}"),
            tokens.range(start + 1),
        )
    })
}

fn declaration(
    path: &str,
    module: &Module,
    tokens: &Tokens,
    name: &str,
    kind: &str,
    imported: bool,
    direct: bool,
) -> Option<Hit> {
    let decl = unique(module.declarations.iter().filter(|d| d.name == name))?;
    if decl.body.kind() != kind || (imported && !decl.public) {
        return None;
    }
    let mut hit = Hit::new(
        path,
        &module.name,
        name,
        format!("{kind} {}.{name}\n{}", module.name, module.purpose),
        tokens.range(tokens.at(&decl.location)? + 1),
    );
    match &decl.body {
        DeclBody::Requirement { text } => hit.detail.push_str(&format!("\n{text}")),
        DeclBody::Operation {
            purpose,
            binding,
            effects,
            ..
        } => {
            if let Some(purpose) = purpose {
                hit.detail.push_str(&format!("\n{purpose}"));
            }
            let file = compiler::relative_path(path, &binding.path).ok()?;
            let _ = write!(
                hit.detail,
                "\nBind: {} {file}::{}",
                binding.language, binding.symbol
            );
            for effect in effects {
                let _ = write!(hit.detail, "\n{} {}", effect.action, effect.resource.name);
            }
            hit.binding = Some((binding.language.clone(), file, binding.symbol.clone()));
            hit.jump_to_source = direct;
        }
        _ => (),
    }
    Some(hit)
}

fn reference<'a>(module: &'a Module, tokens: &Tokens, i: usize) -> Option<(&'a str, &'static str)> {
    let at = |name: &str, loc: &vitrifi::model::Location| {
        tokens
            .at(loc)
            .is_some_and(|start| start == i || (name.contains('.') && i == start + 2))
    };
    fn type_at<'a>(
        ty: &'a TypeExpr,
        at: &impl Fn(&str, &vitrifi::model::Location) -> bool,
    ) -> Option<&'a str> {
        if at(&ty.name, &ty.location) {
            Some(&ty.name)
        } else {
            ty.arguments.iter().find_map(|arg| type_at(arg, at))
        }
    }
    for Declaration { body, .. } in &module.declarations {
        let groups: &[(&str, &[vitrifi::model::Reference])] = match body {
            DeclBody::Operation {
                parameters,
                returns,
                requires,
                ensures,
                calls,
                effects,
                ..
            } => {
                if let Some(name) = parameters
                    .iter()
                    .map(|p| &p.ty)
                    .chain([returns])
                    .find_map(|ty| type_at(ty, &at))
                {
                    return Some((name, "type"));
                }
                for effect in effects {
                    let r = &effect.resource;
                    if at(&r.name, &r.location) {
                        return Some((&r.name, "resource"));
                    }
                }
                &[
                    ("requirement", requires),
                    ("requirement", ensures),
                    ("operation", calls),
                ]
            }
            DeclBody::Boundary { allows, .. } => &[("boundary", allows)],
            DeclBody::Check { covers, .. } => &[("requirement", covers)],
            _ => continue,
        };
        for &(kind, refs) in groups {
            if let Some(r) = refs.iter().find(|r| at(&r.name, &r.location)) {
                return Some((&r.name, kind));
            }
        }
    }
    None
}

fn native(path: &str, tokens: &Tokens, i: usize) -> Option<Hit> {
    let module = target::parse_syntax("buffer.target.vitrifi", tokens.source).ok()?;
    if let Some(hit) = feature(path, &module.name, &module.purpose, tokens, i) {
        return Some(hit);
    }
    let make = |kind: &str, name: &str, start| {
        Hit::new(
            path,
            &module.name,
            name,
            format!("{kind} {}.{name}\n{}", module.name, module.purpose),
            tokens.range(start + 1),
        )
    };
    for op in &module.operations {
        let start = tokens.at(&op.location)?;
        let body = tokens.find(start, "{")?;
        let end = tokens.find(body, "}")?;
        if !(start..end).contains(&i) {
            continue;
        }
        let bind = (body + 1..end)
            .find(|&j| tokens.text(j) == "bind" && matches!(tokens.text(j - 1), "{" | ";"))?;
        if i <= start + 1 || (bind..bind + 3).contains(&i) {
            let op = unique(module.operations.iter().filter(|o| o.name == op.name))?;
            let mut hit = make("operation", &op.name, start);
            let _ = write!(hit.detail, "\nBind: {} {}", module.language, op.binding);
            for effect in &op.effects {
                let _ = write!(hit.detail, "\n{} {}", effect.action, effect.resource);
            }
            hit.jump_to_source = true;
            if let Some((file, symbol)) = op.binding.split_once("::") {
                if module.covers.iter().any(|p| p == file) {
                    hit.binding = Some((module.language.clone(), file.into(), symbol.into()));
                }
            }
            return Some(hit);
        }
    }
    // The target parser preserves declaration positions, not list item
    // positions. Only the last identifier of a parsed list entry is a name.
    let list = (0..i)
        .rev()
        .find(|&j| matches!(tokens.text(j), "[" | "]"))
        .filter(|&j| tokens.text(j) == "[" && matches!(tokens.text(i + 1), "," | "]"))
        .map(|j| tokens.text(j - 1));
    let name = tokens.text(i);
    let declarations = module
        .resources
        .iter()
        .map(|d| ("resource", &d.name, &d.location))
        .chain(
            module
                .boundaries
                .iter()
                .map(|d| ("boundary", &d.name, &d.location)),
        );
    let (kind, name, loc) = unique(declarations.filter(|(kind, n, loc)| {
        let direct = tokens
            .at(loc)
            .is_some_and(|start| start == i || start + 1 == i);
        direct
            || (name == n.as_str()
                && matches!(
                    (*kind, list),
                    ("boundary", Some("dependencies"))
                        | (
                            "resource",
                            Some(
                                "effects"
                                    | "forbid"
                                    | "no_effect_on_rejection"
                                    | "no_effect_on_error"
                            )
                        )
                ))
    }))?;
    Some(make(kind, name, tokens.at(loc)?))
}

fn implementation(ws: &Workspace, language: &str, file: &str, symbol: &str) -> Option<Value> {
    if host::language_for(file)? != language {
        return None;
    }
    let source = ws.read(file)?;
    let host = host::analyze(file, &source);
    if !host.diagnostics.is_empty() {
        return None;
    }
    let def = unique(
        host.symbols
            .iter()
            .filter(|s| s.callable && s.name == symbol),
    )?;
    let name = symbol.split('~').next()?.rsplit('.').next()?;
    if name.is_empty() {
        return None;
    }
    // Host signatures collapse whitespace. Map the matching header back to
    // original byte offsets, never guessing a column from a bare line number.
    let start = source
        .split_inclusive('\n')
        .take(def.line - 1)
        .map(str::len)
        .sum::<usize>();
    let first = def.signature.split_whitespace().next()?;
    let line = source[start..].split('\n').next()?;
    let header = unique(line.match_indices(first).filter_map(|(offset, _)| {
        let mut pos = start + offset;
        for word in def.signature.split_whitespace() {
            let rest = source[pos..].trim_start();
            if !rest.starts_with(word) {
                return None;
            }
            pos = source.len() - rest.len() + word.len();
        }
        Some(start + offset..pos)
    }))?;
    let ident = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let offset = unique(
        source[header.clone()]
            .match_indices(name)
            .filter_map(|(offset, _)| {
                let byte = header.start + offset;
                (!source[..byte].ends_with(ident)
                    && !source[byte + name.len()..].starts_with(ident))
                .then_some(byte)
            }),
    )?;
    Some(tokens::range(&source, offset..offset + name.len()))
}
