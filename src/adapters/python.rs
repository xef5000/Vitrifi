//! Python lexical bindings. Never infer a callee from a matching method name alone.
use super::Resolve;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

enum Binding {
    Function,
    Class,
    Receiver(String),
    Instance(String),
    Import {
        module: String,
        member: Option<String>,
    },
    Modules(BTreeSet<String>),
    Unknown,
}

#[derive(Default)]
pub(super) struct Scope {
    names: BTreeMap<String, Binding>,
    class: bool,
    wildcard: bool,
    attributes: BTreeSet<String>,
}

impl Scope {
    fn bind(&mut self, name: &str, binding: Binding) {
        self.names
            .entry(name.to_owned())
            .and_modify(|old| *old = Binding::Unknown)
            .or_insert(binding);
    }

    fn shadow(&mut self, node: Node, source: &str) {
        let mut stack = vec![node];
        while let Some(node) = stack.pop() {
            match node.kind() {
                "identifier" => self.bind(text(node, source), Binding::Unknown),
                "attribute" => {
                    self.attributes.insert(text(node, source).to_owned());
                }
                "subscript" => (),
                _ => stack.extend(node.named_children(&mut node.walk())),
            }
        }
    }
}

pub(super) type Module = BTreeMap<String, Scope>;

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

fn qualify(scope: &str, name: &str) -> String {
    if scope.is_empty() {
        name.to_owned()
    } else {
        format!("{scope}.{name}")
    }
}

fn imports(scope: &mut Scope, node: Node, source: &str, direct: bool) {
    let from = node
        .child_by_field_name("module_name")
        .map(|n| text(n, source));
    scope.wildcard |= node
        .named_children(&mut node.walk())
        .any(|n| n.kind() == "wildcard_import");
    for item in node.children_by_field_name("name", &mut node.walk()) {
        let name = text(item.child_by_field_name("name").unwrap_or(item), source);
        let alias = item.child_by_field_name("alias").map(|n| text(n, source));
        let local = alias.unwrap_or_else(|| name.split('.').next().unwrap());
        if !direct {
            scope.bind(local, Binding::Unknown);
        } else if from.is_none() && alias.is_none() {
            // `import pkg.a, pkg.b` extends a single package binding.
            let binding = scope
                .names
                .entry(local.to_owned())
                .or_insert_with(|| Binding::Modules(BTreeSet::new()));
            if let Binding::Modules(modules) = binding {
                modules.insert(name.to_owned());
            } else {
                *binding = Binding::Unknown;
            }
        } else {
            scope.bind(
                local,
                Binding::Import {
                    module: from.unwrap_or(name).to_owned(),
                    member: from.map(|_| name.to_owned()),
                },
            );
        }
    }
}

fn collect(module: &mut Module, body: Node, source: &str, owner: &str, mut scope: Scope) {
    if owner.split('.').count() > 64 {
        return;
    }
    let mut stack: Vec<_> = body.named_children(&mut body.walk()).collect();
    while let Some(node) = stack.pop() {
        let direct = node.parent() == Some(body);
        match node.kind() {
            "class_definition" | "function_definition" => {
                let Some(name) = node.child_by_field_name("name") else {
                    continue;
                };
                let Some(inner) = node.child_by_field_name("body") else {
                    continue;
                };
                let name = text(name, source);
                let class = node.kind() == "class_definition";
                let decorated = node.parent().filter(|p| p.kind() == "decorated_definition");
                let mut static_method = false;
                let known = direct
                    || decorated.is_some_and(|p| {
                        p.parent() == Some(body)
                            && scope.class
                            && p.named_children(&mut p.walk())
                                .filter(|d| d.kind() == "decorator")
                                .all(|d| match text(d, source) {
                                    "@staticmethod" => {
                                        static_method = true;
                                        true
                                    }
                                    "@classmethod" => true,
                                    _ => false,
                                })
                    });
                scope.bind(
                    name,
                    if !known {
                        Binding::Unknown
                    } else if class {
                        Binding::Class
                    } else {
                        Binding::Function
                    },
                );
                let mut child = Scope {
                    class,
                    ..Scope::default()
                };
                if let Some(params) = node.child_by_field_name("parameters") {
                    for (i, param) in params.named_children(&mut params.walk()).enumerate() {
                        let arg = param
                            .child_by_field_name("name")
                            .or_else(|| param.named_child(0))
                            .unwrap_or(param);
                        if i == 0
                            && scope.class
                            && !static_method
                            && matches!(text(arg, source), "self" | "cls")
                        {
                            child.bind(text(arg, source), Binding::Receiver(owner.to_owned()));
                        } else {
                            child.shadow(arg, source);
                        }
                    }
                }
                collect(module, inner, source, &qualify(owner, name), child);
                continue;
            }
            "import_statement" | "import_from_statement" => {
                imports(&mut scope, node, source, direct)
            }
            "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause" => {
                if let Some(left) = node.child_by_field_name("left") {
                    let ctor = node
                        .child_by_field_name("right")
                        .filter(|n| {
                            n.kind() == "call"
                                && node.kind() == "assignment"
                                && left.kind() == "identifier"
                                && node.parent().and_then(|p| p.parent()) == Some(body)
                        })
                        .and_then(|n| n.child_by_field_name("function"));
                    if let Some(ctor) = ctor {
                        scope.bind(
                            text(left, source),
                            Binding::Instance(text(ctor, source).to_owned()),
                        );
                    } else {
                        scope.shadow(left, source);
                    }
                }
            }
            "named_expression" | "as_pattern" | "lambda" => {
                for field in ["name", "alias", "parameters"] {
                    if let Some(target) = node.child_by_field_name(field) {
                        scope.shadow(target, source);
                    }
                }
            }
            "global_statement" | "nonlocal_statement" | "delete_statement" | "case_pattern" => {
                scope.shadow(node, source)
            }
            _ => (),
        }
        stack.extend(node.named_children(&mut node.walk()));
    }
    module.insert(owner.to_owned(), scope);
}

pub(super) fn parse(tree: &tree_sitter::Tree, source: &str) -> Option<Module> {
    if tree.root_node().has_error() {
        return None;
    }
    let mut module = Module::new();
    collect(&mut module, tree.root_node(), source, "", Scope::default());
    Some(module)
}

// Resolve an individual import rather than searching all imported files. A package
// initializer is not a candidate for every name imported from a child module.
fn imported(
    ctx: &Resolve<'_>,
    path: &str,
    module: &str,
    member: Option<&str>,
) -> Option<(String, Option<String>)> {
    let rest = module.trim_start_matches('.');
    let dots = module.len() - rest.len();
    let mut bases = vec!["", "src", "lib"];
    if dots > 0 {
        let mut dir = path;
        for _ in 0..dots {
            dir = dir.rsplit_once('/')?.0;
        }
        bases = vec![dir];
    }
    let mut matches = Vec::new();
    for base in bases {
        let root = format!("{base}/{}", rest.replace('.', "/"))
            .trim_matches('/')
            .to_owned();
        let mut hits = Vec::new();
        for part in [Some(root.clone()), member.map(|m| format!("{root}/{m}"))]
            .into_iter()
            .flatten()
        {
            let paths = [format!("{part}.py"), format!("{part}/__init__.py")];
            let mut found = paths.into_iter().filter(|p| ctx.sources.contains_key(p));
            hits.push(found.next());
            if found.next().is_some() {
                return None;
            }
        }
        let parent = hits.remove(0);
        let child = hits.pop().flatten();
        if let Some(child) = child {
            if let Some(parent) = parent {
                if !parent.ends_with("/__init__.py") {
                    return None;
                }
                let package = ctx.index.python.get(parent.as_str())?;
                let name = member?;
                if package[""].wildcard {
                    return None;
                }
                if let Some(binding) = package[""].names.get(name) {
                    // `from . import db` in __init__.py exposes the child itself.
                    if !matches!(binding, Binding::Import {module, member: Some(export)} if module == "." && export == name)
                    {
                        return None;
                    }
                }
            }
            matches.push((child, None));
        } else if let Some(parent) = parent {
            matches.push((parent, member.map(str::to_owned)));
        }
    }
    (matches.len() == 1).then(|| matches.remove(0))
}

fn lookup<'a, 'm>(
    module: &'m Module,
    mut owner: &'a str,
    name: &str,
    expression: &str,
) -> Option<(&'a str, &'m Binding)> {
    loop {
        let scope = module.get(owner)?;
        if scope.wildcard || scope.attributes.contains(expression) {
            return None;
        }
        if !scope.class {
            if let Some(binding) = scope.names.get(name) {
                return Some((owner, binding));
            }
        }
        if owner.is_empty() {
            return None;
        }
        owner = owner.rsplit_once('.').map_or("", |(parent, _)| parent);
    }
}

pub(super) fn shadowed_builtin(ctx: &Resolve<'_>) -> bool {
    let Some(module) = ctx.index.python.get(ctx.file.path.as_str()) else {
        return true;
    };
    let mut owner = ctx.symbol.name.as_str();
    while let Some(scope) = module.get(owner) {
        if scope.wildcard || (!scope.class && scope.names.contains_key(ctx.call)) {
            return true;
        }
        if owner.is_empty() {
            return false;
        }
        owner = owner.rsplit_once('.').map_or("", |(parent, _)| parent);
    }
    true
}

fn target(ctx: &Resolve<'_>) -> Option<String> {
    let mut path = ctx.file.path.clone();
    let mut module = ctx.index.python.get(path.as_str())?;
    let mut owner = ctx.symbol.name.clone();
    let mut expression = ctx.call.to_owned();
    let mut instance = false;
    let mut seen = BTreeSet::new();
    // Bound cyclic package re-exports and chains of aliases.
    for _ in 0..32 {
        if !seen.insert((path.clone(), owner.clone(), expression.clone())) {
            return None;
        }
        let (name, suffix) = expression.split_once('.').unwrap_or((&expression, ""));
        let (name, constructed) = match name.strip_suffix("()") {
            Some(name) if !suffix.is_empty() => (name, true),
            _ => (name, false),
        };
        let (scope, binding) = lookup(module, &owner, name, &expression)?;
        let id = match binding {
            Binding::Function if suffix.is_empty() && !instance && !constructed => {
                qualify(scope, name)
            }
            Binding::Class | Binding::Receiver(_) => {
                let class = if let Binding::Receiver(class) = binding {
                    if suffix.is_empty() || constructed || instance {
                        return None;
                    }
                    class.clone()
                } else {
                    qualify(scope, name)
                };
                let method = if suffix.is_empty() {
                    "__init__"
                } else {
                    suffix
                };
                if !matches!(module.get(&class)?.names.get(method)?, Binding::Function) {
                    return None;
                }
                qualify(&class, method)
            }
            Binding::Instance(ctor) if !suffix.is_empty() && !instance && !constructed => {
                instance = true;
                owner = scope.to_owned();
                expression = format!("{ctor}.{suffix}");
                continue;
            }
            Binding::Import { .. } | Binding::Modules(_) => {
                let (spec, member, suffix) = match binding {
                    Binding::Import { module, member } => (module, member.as_deref(), suffix),
                    Binding::Modules(modules) => {
                        let spec = modules
                            .iter()
                            .filter(|m| {
                                expression
                                    .strip_prefix(m.as_str())
                                    .is_some_and(|s| s.starts_with('.'))
                            })
                            .max_by_key(|m| m.len())?;
                        (spec, None, &expression[spec.len() + 1..])
                    }
                    _ => unreachable!(),
                };
                let (file, exported) = imported(ctx, &path, spec, member)?;
                if let Some(exported) = exported {
                    instance |= constructed;
                    expression = if suffix.is_empty() {
                        exported
                    } else {
                        format!("{exported}.{suffix}")
                    };
                } else {
                    if constructed || suffix.is_empty() {
                        return None;
                    }
                    expression = suffix.to_owned();
                }
                owner.clear();
                module = ctx.index.python.get(file.as_str())?;
                path = file;
                continue;
            }
            _ => return None,
        };
        let id = format!("{path}::{id}");
        return ctx.ids.contains(&id).then_some(id);
    }
    None
}

pub(super) fn resolve(ctx: &Resolve<'_>) -> Option<BTreeSet<String>> {
    Some(target(ctx).into_iter().collect())
}
