//! Follow value bindings, not every same-named declaration in imported files.
use super::Resolve;
use std::collections::{BTreeMap, BTreeSet};
use tree_sitter::Node;

pub(super) fn resolve(ctx: &Resolve<'_>) -> Option<BTreeSet<String>> {
    Some(target(ctx).into_iter().collect())
}

#[derive(Clone, Copy)]
enum Binding<'a> {
    Local(&'a str),
    Imported(&'a str, &'a str),
    Namespace(&'a str),
    Require(&'a str),
    Unknown,
}

#[derive(Default)]
pub(super) struct Module<'a> {
    imports: BTreeMap<&'a str, Binding<'a>>,
    exports: BTreeMap<&'a str, Binding<'a>>,
    stars: Vec<&'a str>,
    dynamic_exports: bool,
}

fn bind<'a>(map: &mut BTreeMap<&'a str, Binding<'a>>, name: &'a str, value: Binding<'a>) {
    map.entry(name)
        .and_modify(|b| *b = Binding::Unknown)
        .or_insert(value);
}

fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count())
        .filter_map(move |i| node.named_child(i))
        .filter(|n| !n.is_extra())
}

fn field<'a>(node: Node, name: &str, src: &'a str) -> Option<&'a str> {
    Some(&src[node.child_by_field_name(name)?.byte_range()])
}

fn has(node: Node, token: &str) -> bool {
    (0..node.child_count()).any(|i| node.child(i).is_some_and(|c| c.kind() == token))
}

fn module_name<'a>(node: Node, src: &'a str) -> Option<&'a str> {
    (node.kind() == "string").then(|| src[node.byte_range()].trim_matches(['\'', '"']))
}

impl<'a> Module<'a> {
    pub(super) fn read(root: Node, src: &'a str) -> Self {
        use Binding::*;
        let mut module = Self::default();
        for stmt in children(root) {
            let from = stmt
                .child_by_field_name("source")
                .and_then(|s| module_name(s, src));
            match stmt.kind() {
                "import_statement" if !has(stmt, "type") => {
                    let Some(path) = from else { continue };
                    for item in children(stmt)
                        .filter(|n| n.kind() == "import_clause")
                        .flat_map(children)
                    {
                        match item.kind() {
                            "identifier" => bind(
                                &mut module.imports,
                                &src[item.byte_range()],
                                Imported(path, "default"),
                            ),
                            "namespace_import" => {
                                if let Some(id) = children(item).next() {
                                    bind(
                                        &mut module.imports,
                                        &src[id.byte_range()],
                                        Namespace(path),
                                    );
                                }
                            }
                            "named_imports" => {
                                for spec in children(item).filter(|n| !has(*n, "type")) {
                                    if let Some(name) = field(spec, "name", src) {
                                        bind(
                                            &mut module.imports,
                                            field(spec, "alias", src).unwrap_or(name),
                                            Imported(path, name),
                                        );
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "export_statement" if !has(stmt, "type") => {
                    if has(stmt, "default") {
                        let value = stmt
                            .child_by_field_name("declaration")
                            .or_else(|| stmt.child_by_field_name("value"));
                        let binding = value.map_or(Unknown, |v| match v.kind() {
                            "identifier" => Local(&src[v.byte_range()]),
                            "arrow_function"
                            | "function_expression"
                            | "function_declaration"
                            | "generator_function"
                            | "generator_function_declaration"
                            | "class_declaration" => {
                                Local(field(v, "name", src).unwrap_or("default"))
                            }
                            _ => Unknown,
                        });
                        bind(&mut module.exports, "default", binding);
                    } else if let Some(decl) = stmt.child_by_field_name("declaration") {
                        if let Some(name) = field(decl, "name", src) {
                            bind(&mut module.exports, name, Local(name));
                        }
                        for var in children(decl).filter(|n| n.kind() == "variable_declarator") {
                            if let Some(name) = field(var, "name", src) {
                                bind(&mut module.exports, name, Local(name));
                            }
                        }
                    } else if has(stmt, "*") {
                        if let Some(path) = from {
                            module.stars.push(path);
                        }
                    } else {
                        for spec in children(stmt)
                            .filter(|n| n.kind() == "export_clause")
                            .flat_map(children)
                            .filter(|n| !has(*n, "type"))
                        {
                            if let Some(name) = field(spec, "name", src) {
                                let value = from.map_or(Local(name), |path| Imported(path, name));
                                bind(
                                    &mut module.exports,
                                    field(spec, "alias", src).unwrap_or(name),
                                    value,
                                );
                            }
                        }
                    }
                }
                "lexical_declaration" if has(stmt, "const") => {
                    for var in children(stmt).filter(|n| n.kind() == "variable_declarator") {
                        module.require(var, src);
                    }
                }
                "expression_statement" => {
                    for expr in children(stmt).filter(|n| n.kind() == "assignment_expression") {
                        module.assignment(expr, src);
                    }
                }
                _ => {}
            }
        }
        module
    }

    fn require(&mut self, var: Node, src: &'a str) {
        let (Some(name), Some(value)) = (
            var.child_by_field_name("name"),
            var.child_by_field_name("value"),
        ) else {
            return;
        };
        if value.kind() != "call_expression" || field(value, "function", src) != Some("require") {
            return;
        }
        let Some(args) = value.child_by_field_name("arguments") else {
            return;
        };
        let mut args = children(args);
        let Some(path) = args.next().and_then(|arg| module_name(arg, src)) else {
            return;
        };
        if args.next().is_some() {
            return;
        }
        match name.kind() {
            "identifier" => bind(
                &mut self.imports,
                &src[name.byte_range()],
                Binding::Require(path),
            ),
            "object_pattern" => {
                for part in children(name) {
                    if part.kind() == "shorthand_property_identifier_pattern" {
                        let key = &src[part.byte_range()];
                        bind(&mut self.imports, key, Binding::Imported(path, key));
                    } else if let (Some(key), Some(local)) =
                        (field(part, "key", src), field(part, "value", src))
                    {
                        bind(&mut self.imports, local, Binding::Imported(path, key));
                    }
                }
            }
            _ => {}
        }
    }

    fn assignment(&mut self, expr: Node, src: &'a str) {
        let (Some(left), Some(right)) =
            (field(expr, "left", src), expr.child_by_field_name("right"))
        else {
            return;
        };
        if left.starts_with("exports[")
            || left.starts_with("module.exports[")
            || (left == "module.exports" && !self.exports.is_empty())
        {
            self.dynamic_exports = true;
            return;
        }
        if left == "module.exports" && right.kind() == "object" {
            for pair in children(right) {
                if pair.kind() == "spread_element"
                    || pair
                        .child_by_field_name("key")
                        .is_some_and(|n| n.kind() == "computed_property_name")
                {
                    self.dynamic_exports = true;
                } else if pair.kind() == "shorthand_property_identifier" {
                    let key = &src[pair.byte_range()];
                    bind(&mut self.exports, key, Binding::Local(key));
                } else if let Some(key) = field(pair, "key", src) {
                    let value = match pair.child_by_field_name("value") {
                        Some(v) if v.kind() == "identifier" => Binding::Local(&src[v.byte_range()]),
                        Some(v) if matches!(v.kind(), "function_expression" | "arrow_function") => {
                            Binding::Local(key)
                        }
                        _ => Binding::Unknown,
                    };
                    bind(&mut self.exports, key, value);
                }
            }
        } else {
            let key = if left == "module.exports" {
                "default"
            } else if let Some(key) = left
                .strip_prefix("exports.")
                .or_else(|| left.strip_prefix("module.exports."))
            {
                key
            } else {
                return;
            };
            let value = match right.kind() {
                "identifier" => Binding::Local(&src[right.byte_range()]),
                "function_expression" => {
                    field(right, "name", src).map_or(Binding::Unknown, Binding::Local)
                }
                _ => Binding::Unknown,
            };
            bind(&mut self.exports, key, value);
        }
    }
}

fn binds(pattern: Node, src: &str, name: &str) -> bool {
    // In `{ save: callback = fallback }`, only `callback` is a binding.
    let mut stack = vec![pattern];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                if &src[node.byte_range()] == name {
                    return true;
                }
            }
            "pair_pattern" => stack.extend(node.child_by_field_name("value")),
            "assignment_pattern" | "object_assignment_pattern" => {
                stack.extend(node.child_by_field_name("left"))
            }
            "required_parameter" | "optional_parameter" => {
                stack.extend(node.child_by_field_name("pattern"))
            }
            "variable_declarator" => stack.extend(node.child_by_field_name("name")),
            "formal_parameters"
            | "array_pattern"
            | "object_pattern"
            | "rest_pattern"
            | "lexical_declaration"
            | "variable_declaration" => stack.extend(children(node)),
            _ => {}
        }
    }
    false
}

fn shadowed(root: Node, ctx: &Resolve<'_>, name: &str) -> bool {
    let declares = |p: Node| binds(p, ctx.source, name);
    let mut node = root.descendant_for_point_range(ctx.point, ctx.point);
    while let Some(scope) = node {
        if scope
            .child_by_field_name("parameters")
            .is_some_and(declares)
            || scope.child_by_field_name("parameter").is_some_and(declares)
        {
            return true;
        }
        let loop_binding = match scope.kind() {
            "for_in_statement" => scope.child_by_field_name("left"),
            "for_statement" => scope.child_by_field_name("initializer"),
            _ => None,
        };
        if loop_binding.is_some_and(declares) {
            return true;
        }
        if scope.kind() == "statement_block" {
            for decl in children(scope) {
                if matches!(decl.kind(), "function_declaration" | "class_declaration")
                    && field(decl, "name", ctx.source) == Some(name)
                {
                    return true;
                }
                if declares(decl) {
                    return true;
                }
            }
        }
        node = scope.parent();
    }
    false
}

pub(super) fn shadowed_builtin(ctx: &Resolve<'_>) -> bool {
    let path = ctx.file.path.as_str();
    ctx.index
        .trees
        .get(path)
        .is_none_or(|t| shadowed(t.root_node(), ctx, ctx.call))
        || ctx
            .index
            .scripts
            .get(path)
            .is_some_and(|m| m.imports.contains_key(ctx.call))
}

fn target(ctx: &Resolve<'_>) -> Option<String> {
    let mut file = ctx.file;
    let mut name = ctx.call.to_owned();
    let mut visited = BTreeSet::new();
    loop {
        let caller = visited.is_empty();
        if !visited.insert((&file.path, name.clone())) {
            return None;
        }
        let root = ctx.index.trees.get(file.path.as_str())?.root_node();
        let module = ctx.index.scripts.get(file.path.as_str())?;
        let (base, member) = name.split_once('.').unwrap_or((&name, ""));
        if caller && shadowed(root, ctx, base) {
            return None;
        }
        let mut binding = if caller {
            Binding::Local(base)
        } else if module.dynamic_exports {
            return None;
        } else if let Some(value) = module.exports.get(base) {
            *value
        } else if let [path] = module.stars.as_slice() {
            if base == "default" {
                return None;
            }
            Binding::Imported(path, base)
        } else {
            return None;
        };
        if let Binding::Local(key) = binding {
            if let Some(value) = module.imports.get(key) {
                binding = *value;
            }
        }
        let suffix = |key: &str| {
            if member.is_empty() {
                key.to_owned()
            } else {
                format!("{key}.{member}")
            }
        };
        let (path, next) = match binding {
            Binding::Local(key) => {
                let key = if caller && key == "this" {
                    ctx.symbol.name.rsplit_once('.')?.0
                } else {
                    key
                };
                let id = format!("{}::{}", file.path, suffix(key));
                return ctx.ids.get(&id).cloned();
            }
            Binding::Imported(path, key) => (path, suffix(key)),
            Binding::Require(path) if member.is_empty() => (path, "default".to_owned()),
            Binding::Namespace(path) | Binding::Require(path) if !member.is_empty() => {
                (path, member.to_owned())
            }
            _ => return None,
        };
        let import = file.imports.iter().find(|i| i.module == path)?;
        let resolved = ctx.resolver.resolve(file, import);
        let [path] = resolved.as_slice() else {
            return None;
        };
        file = ctx.files.iter().find(|f| &f.path == path)?;
        name = next;
    }
}
