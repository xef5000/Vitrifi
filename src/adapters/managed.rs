//! Managed-language lexical candidates and bounded, syntax-only effect sites.
use super::Resolve;
use crate::effects::{classify_sql, Effect};
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser, Tree};

fn parse(language: &str, source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    let grammar = match language {
        "csharp" => tree_sitter_c_sharp::LANGUAGE.into(),
        "kotlin" => tree_sitter_kotlin_ng::LANGUAGE.into(),
        _ => return None,
    };
    parser.set_language(&grammar).ok()?;
    parser.parse(source, None)
}

fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count())
        .filter_map(move |i| node.named_child(i))
        .filter(|n| !n.is_extra())
}

#[derive(Default)]
struct Imports<'a> {
    named: Vec<(&'a str, &'a str)>,
    open: Vec<&'a str>,
    namespaces: Vec<&'a str>,
}

fn imports<'a>(root: Node<'_>, source: &'a str) -> Imports<'a> {
    let text = |n: Node| &source[n.byte_range()];
    let mut result = Imports::default();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let token =
            |kind| (0..n.child_count()).any(|i| n.child(i).is_some_and(|x| x.kind() == kind));
        match n.kind() {
            "compilation_unit" | "source_file" | "namespace_declaration" | "declaration_list" => {
                stack.extend(children(n))
            }
            "using_directive" if !n.has_error() => {
                let Some(target) = children(n).last() else {
                    continue;
                };
                let path = text(target).trim_start_matches("global::");
                if let Some(alias) = n.child_by_field_name("name") {
                    result.named.push((text(alias), path));
                } else if token("static") {
                    result.open.push(path);
                } else {
                    // Namespace imports bring types, not their static methods, into scope.
                    result.namespaces.push(path);
                }
            }
            "import" if !n.has_error() => {
                let Some(target) = children(n).find(|c| c.kind() == "qualified_identifier") else {
                    continue;
                };
                let path = text(target);
                if token("*") {
                    result.open.push(path);
                } else {
                    let alias = children(n)
                        .find(|c| c.kind() == "identifier")
                        .map(text)
                        .unwrap_or_else(|| path.rsplit('.').next().unwrap());
                    result.named.push((alias, path));
                }
            }
            _ => {}
        }
    }
    result
}

fn qualified(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.into()
    } else {
        format!("{prefix}.{name}")
    }
}

impl Imports<'_> {
    fn expand(&self, call: &str) -> Option<String> {
        let (first, rest) = call.split_once('.').unwrap_or((call, ""));
        let mut matching = self.named.iter().filter(|(alias, _)| *alias == first);
        let (_, path) = matching.next()?;
        if matching.next().is_some() {
            // A conflicting alias must not fall back to a same-named local declaration.
            return Some(String::new());
        }
        Some(if rest.is_empty() {
            path.to_string()
        } else {
            qualified(path, rest)
        })
    }
}

fn binds(node: Node, source: &str, name: &str) -> bool {
    let named = |n: Node| {
        source[n.byte_range()]
            .trim_matches('`')
            .trim_start_matches('@')
            == name
    };
    match node.kind() {
        "parameter" | "variable_declarator" => node
            .child_by_field_name("name")
            .or_else(|| children(node).find(|c| c.kind() == "identifier"))
            .is_some_and(named),
        "implicit_parameter" => named(node),
        "variable_declaration" if node.child_by_field_name("type").is_none() => children(node)
            .find(|c| c.kind() == "identifier")
            .is_some_and(named),
        "variable_declaration"
        | "local_declaration_statement"
        | "property_declaration"
        | "multi_variable_declaration"
        | "parameter_list"
        | "function_value_parameters"
        | "lambda_parameters" => children(node).any(|c| binds(c, source, name)),
        _ => false,
    }
}

fn shadowed(mut node: Node, source: &str, name: &str) -> bool {
    // Only inspect declarations on the path to the call, never sibling blocks.
    while let Some(scope) = node.parent() {
        if matches!(
            scope.kind(),
            "class_body" | "declaration_list" | "source_file" | "compilation_unit"
        ) {
            break;
        }
        let mut previous = node.prev_named_sibling();
        while let Some(decl) = previous {
            if binds(decl, source, name) {
                return true;
            }
            previous = decl.prev_named_sibling();
        }
        node = scope;
    }
    false
}

pub(super) fn resolve(ctx: &Resolve<'_>) -> Option<BTreeSet<String>> {
    let lang = ctx.file.language.as_str();
    let mut result = BTreeSet::new();
    let call = ctx.call.trim_start_matches("global::");
    if !call
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
    {
        return Some(result);
    }
    let root = ctx.index.trees.get(ctx.file.path.as_str())?.root_node();
    if call == ctx.call && !call.starts_with("this.") {
        let node = root.descendant_for_point_range(ctx.point, ctx.point)?;
        if shadowed(node, ctx.source, call.split('.').next()?) {
            return Some(result);
        }
    }
    let package = ctx.file.package.as_deref().unwrap_or_default();
    let mut names = BTreeSet::new();
    if let Some(scope) = ctx.symbol.name.rsplit_once('.').map(|(s, _)| s) {
        if !call.contains('.') || call.starts_with("this.") {
            let method = call.strip_prefix("this.").unwrap_or(call);
            names.insert(qualified(package, &qualified(scope, method)));
        }
    }
    if call != ctx.call {
        names.insert(call.to_owned());
    } else if !call.starts_with("this.") {
        let bindings = if ctx.file.imports.is_empty() {
            Imports::default()
        } else {
            imports(root, ctx.source)
        };
        if let Some(expanded) = bindings.expand(call) {
            names.insert(expanded);
        } else {
            for prefix in bindings.open {
                names.insert(qualified(prefix, call));
            }
            if call.contains('.') {
                for prefix in bindings.namespaces {
                    names.insert(qualified(prefix, call));
                }
                names.insert(call.to_owned());
            }
            names.insert(qualified(package, call));
        }
    }
    for file in ctx.files.iter().filter(|file| file.language == lang) {
        for name in &names {
            let relative = match &file.package {
                Some(pkg) => {
                    let Some(relative) = name.strip_prefix(pkg).and_then(|n| n.strip_prefix('.'))
                    else {
                        continue;
                    };
                    relative
                }
                None => name,
            };
            let id = format!("{}::{relative}", file.path);
            if ctx.ids.contains(&id) {
                if file
                    .symbols
                    .iter()
                    .filter(|s| s.callable && s.name == relative)
                    .count()
                    != 1
                {
                    return Some(BTreeSet::new());
                }
                result.insert(id);
            }
        }
    }
    Some(result)
}

fn first_arg(call: Node<'_>) -> Option<Node<'_>> {
    let args = call
        .child_by_field_name("arguments")
        .or_else(|| children(call).find(|n| n.kind() == "value_arguments"))?;
    let arg = children(args).next()?;
    let mut values = children(arg);
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn literal<'a>(language: &str, source: &'a str, n: Node) -> Option<&'a str> {
    let raw = &source[n.byte_range()];
    if n.has_error() || (language == "kotlin" && raw.contains('$')) {
        return None;
    }
    match n.kind() {
        "string_literal" if !raw.contains('\\') => raw.strip_prefix('"')?.strip_suffix('"'),
        "multiline_string_literal" => raw.strip_prefix("\"\"\"")?.strip_suffix("\"\"\""),
        "verbatim_string_literal" if !raw.contains("\"\"") => {
            raw.strip_prefix("@\"")?.strip_suffix('"')
        }
        _ => None,
    }
}

fn site(language: &str, source: &str, node: Node, bindings: &Imports) -> Option<Effect> {
    let kotlin = language == "kotlin";
    let function = if kotlin {
        children(node).next()?
    } else {
        node.child_by_field_name("function")?
    };
    let text = |n: Node| &source[n.byte_range()];
    let raw = text(function);
    // Preserve the original spelling in evidence, but match Dapper's Query<T> as Query.
    let name = if !kotlin
        && function
            .child_by_field_name("name")
            .is_some_and(|n| n.kind() == "generic_name")
    {
        raw.split_once('<')?.0
    } else {
        raw
    };
    let expanded = bindings.expand(name).or_else(|| {
        (!kotlin && !name.contains('.') && bindings.open.contains(&"System.IO.File"))
            .then(|| qualified("System.IO.File", name))
    });
    let callee = expanded
        .as_deref()
        .unwrap_or(name)
        .trim_start_matches("global::");
    let arg = |call| first_arg(call).and_then(|n| literal(language, source, n));
    let (receiver, method) = callee.rsplit_once('.')?;
    let (operation, resource) = if kotlin
        && function.kind() == "navigation_expression"
        && children(function).next()?.kind() == "call_expression"
    {
        let constructor = children(function).next()?;
        let ty = text(children(constructor).next()?);
        if shadowed(node, source, ty.split('.').next()?) {
            return None;
        }
        if !matches!(
            bindings.expand(ty).as_deref().unwrap_or(ty),
            "File" | "java.io.File" | "Path" | "kotlin.io.path.Path"
        ) {
            return None;
        }
        let op = match method {
            "readText" | "readLines" | "readBytes" | "inputStream" => "fs.read",
            "writeText" | "writeBytes" | "appendText" | "appendBytes" | "delete"
            | "outputStream" => "fs.write",
            _ => return None,
        };
        let args = children(constructor).find(|n| n.kind() == "value_arguments")?;
        let path = (children(args).count() == 1)
            .then(|| arg(constructor))
            .flatten();
        (op.into(), path.map(str::to_owned))
    } else if !callee
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
    {
        return None;
    } else if !kotlin && matches!(receiver, "File" | "System.IO.File") {
        if shadowed(node, source, raw.split('.').next()?) {
            return None;
        }
        let op = match method.strip_suffix("Async").unwrap_or(method) {
            "ReadAllText" | "ReadAllBytes" | "ReadAllLines" | "ReadLines" | "OpenRead"
            | "OpenText" => "fs.read",
            "WriteAllText" | "WriteAllBytes" | "WriteAllLines" | "AppendAllText"
            | "AppendAllLines" | "OpenWrite" | "Create" | "Delete" => "fs.write",
            _ => return None,
        };
        (op.into(), arg(node).map(str::to_owned))
    } else {
        match (language, method.strip_suffix("Async").unwrap_or(method)) {
            (
                "csharp",
                "Query" | "QueryFirst" | "QuerySingle" | "Execute" | "ExecuteScalar"
                | "ExecuteSqlRaw" | "FromSqlRaw",
            )
            | (
                "kotlin",
                "query" | "execute" | "executeQuery" | "executeUpdate" | "execSQL" | "rawQuery"
                | "prepareStatement",
            ) => arg(node)
                .map(classify_sql)
                .unwrap_or_else(|| ("db.unknown".into(), None)),
            _ => return None,
        }
    };
    Some(Effect {
        line: node.start_position().row + 1,
        column: node.start_position().column + 1,
        operation,
        resource: if node.has_error() { None } else { resource },
        call: text(function)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    })
}

pub(crate) fn effects(language: &str, source: &str) -> Vec<Effect> {
    let mut effects = vec![];
    let Some(tree) = parse(language, source) else {
        return effects;
    };
    let bindings = imports(tree.root_node(), source);
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if matches!(node.kind(), "invocation_expression" | "call_expression") {
            if let Some(effect) = site(language, source, node, &bindings) {
                effects.push(effect);
            }
        }
        for i in (0..node.named_child_count()).rev() {
            if let Some(child) = node.named_child(i) {
                stack.push(child);
            }
        }
    }
    effects
}
