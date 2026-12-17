//! Lexical C/C++ evidence. Neither preprocessing nor linkage is simulated.
use super::Resolve;
use crate::effects::{classify_sql, Effect};
use std::{collections::BTreeSet, path::Path};
use tree_sitter::{Node, Parser, Tree};

fn parse(language: &str, source: &str) -> Option<Tree> {
    let grammar = match language {
        "c" => tree_sitter_c::LANGUAGE.into(),
        "cpp" => tree_sitter_cpp::LANGUAGE.into(),
        _ => return None,
    };
    let mut parser = Parser::new();
    parser.set_language(&grammar).ok()?;
    parser.parse(source, None)
}

fn nodes(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut stack = vec![root];
    std::iter::from_fn(move || {
        let node = stack.pop()?;
        stack.extend(
            (0..node.named_child_count())
                .rev()
                .filter_map(|i| node.named_child(i)),
        );
        Some(node)
    })
}

fn text<'s>(node: Node, source: &'s str) -> &'s str {
    &source[node.byte_range()]
}

struct Declaration {
    name: String,
    signature: Vec<String>,
    prototype: bool,
    external: bool,
}

// Compare lexical type tokens, not parameter names or formatting. Unknown
// equivalences (e.g. aliases) are intentionally not treated as matches.
fn signature(node: Node, source: &str) -> Vec<String> {
    let name = node.child_by_field_name("declarator");
    let mut tokens = Vec::new();
    let mut stack = vec![node];
    while let Some(part) = stack.pop() {
        if part.is_extra()
            || part.kind() == "identifier"
                && part
                    .parent()
                    .is_some_and(|p| p.child_by_field_name("declarator") == Some(part))
        {
            continue;
        }
        if part.child_count() == 0 {
            tokens.push(text(part, source).to_owned());
            continue;
        }
        let first = stack.len();
        let mut cursor = part.walk();
        for child in part.children(&mut cursor) {
            if part.kind() == "optional_parameter_declaration" && child.kind() == "=" {
                break;
            }
            if Some(child) != name {
                stack.push(child);
            }
        }
        stack[first..].reverse();
    }
    tokens
}

fn declarations(ctx: &Resolve<'_>, path: &str, leaf: &str) -> Vec<Declaration> {
    let mut entries = Vec::new();
    let Some(source) = ctx.sources.get(path).filter(|src| src.contains(leaf)) else {
        return entries;
    };
    // In the caller one occurrence is already accounted for by the call.
    if path == ctx.file.path && source.match_indices(leaf).nth(1).is_none() {
        return entries;
    }
    let parsed;
    let tree = if let Some(tree) = ctx.index.trees.get(path) {
        tree
    } else {
        let Some(tree) = parse(&ctx.file.language, source) else {
            return entries;
        };
        parsed = tree;
        &parsed
    };
    for node in
        nodes(tree.root_node()).filter(|n| n.kind() == "function_declarator" && !n.has_error())
    {
        let Some(name) = node.child_by_field_name("declarator") else {
            continue;
        };
        if !matches!(
            name.kind(),
            "identifier" | "field_identifier" | "qualified_identifier"
        ) || text(name, source).rsplit("::").next() != Some(leaf)
        {
            continue;
        }
        let mut parts = vec![text(name, source).replace("::", ".")];
        let mut cursor = node;
        let mut prototype = true;
        let mut external = true;
        while let Some(parent) = cursor.parent() {
            match parent.kind() {
                "class_specifier" | "struct_specifier" | "namespace_definition" => {
                    let Some(scope) = parent.child_by_field_name("name") else {
                        break;
                    };
                    parts.push(text(scope, source).replace("::", "."));
                }
                "declaration" => {
                    external = !text(parent, source)
                        .split_whitespace()
                        .any(|w| w == "static")
                }
                "function_definition" if parent.child_by_field_name("body") == Some(cursor) => {
                    // Block declarations belong only to the calling function.
                    if path != ctx.file.path
                        || !ctx.symbol.call_sites.iter().any(|&(line, column)| {
                            let point = tree_sitter::Point::new(line - 1, column - 1);
                            cursor.start_position() <= point && point < cursor.end_position()
                        })
                    {
                        break;
                    }
                    external = false;
                }
                "function_definition" => prototype = false,
                "parameter_declaration" | "type_definition" => break,
                "translation_unit" => {
                    parts.reverse();
                    entries.push(Declaration {
                        name: parts.join("."),
                        signature: signature(node, source),
                        prototype,
                        external,
                    });
                }
                _ => (),
            }
            cursor = parent;
        }
    }
    entries
}

fn definitions(ctx: &Resolve<'_>, path: &str, name: &str, result: &mut BTreeSet<String>) {
    let id = format!("{path}::{name}");
    if ctx.ids.contains(&id) {
        result.insert(id);
    } else {
        // Host overloads have a signature hash. Keep all candidates, never pick one.
        let prefix = format!("{id}~");
        result.extend(
            ctx.ids
                .range(prefix.clone()..)
                .take_while(|s| s.starts_with(&prefix))
                .cloned(),
        );
    }
}

fn implementations(ctx: &Resolve<'_>, headers: &[&str], name: &str, result: &mut BTreeSet<String>) {
    for file in ctx.files {
        if file.path == ctx.file.path
            || ctx.imports.contains(&file.path)
            || !matches!(
                Path::new(&file.path).extension().and_then(|s| s.to_str()),
                Some("c" | "cpp" | "cc" | "cxx")
            )
        {
            continue;
        }
        if !file.symbols.iter().any(|s| {
            s.callable
                && s.name.split('~').next() == Some(name)
                && !s.signature.split_whitespace().any(|w| w == "static")
        }) {
            continue;
        }
        let sibling = headers.iter().any(|path| {
            Path::new(&file.path).with_extension("") == Path::new(path).with_extension("")
        });
        if sibling
            || file
                .imports
                .iter()
                .filter(|i| i.kind == "include")
                .any(|i| {
                    ctx.resolver
                        .resolve(file, i)
                        .iter()
                        .any(|p| headers.contains(&p.as_str()))
                })
        {
            definitions(ctx, &file.path, name, result);
        }
    }
}

pub(super) fn resolve(ctx: &Resolve<'_>) -> Option<BTreeSet<String>> {
    let mut result = BTreeSet::new();
    let call = ctx.call.replace(' ', "");
    let member = call.strip_prefix("this->");
    let name = member.unwrap_or(&call).trim_start_matches("::");
    if !name
        .split("::")
        .all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '_'))
    {
        return Some(result);
    }
    let leaf = name.rsplit("::").next()?;
    let visible: Vec<_> = ctx
        .imports
        .iter()
        .chain([&ctx.file.path])
        .map(|path| (path.as_str(), declarations(ctx, path, leaf)))
        .collect();
    let name = name.replace("::", ".");
    let mut scope = if call.starts_with("::") {
        None
    } else {
        ctx.symbol.name.rsplit_once('.').map(|(s, _)| s)
    };
    loop {
        let qualified = scope.map_or_else(|| name.clone(), |s| format!("{s}.{name}"));
        definitions(ctx, &ctx.file.path, &qualified, &mut result);
        for path in ctx.imports {
            definitions(ctx, path, &qualified, &mut result);
        }
        let mut headers = Vec::new();
        let mut signatures = BTreeSet::new();
        for (path, entries) in &visible {
            for entry in entries.iter().filter(|e| e.name == qualified) {
                signatures.insert(entry.signature.clone());
                if entry.prototype && entry.external && *path != ctx.file.path {
                    headers.push(*path);
                }
            }
        }
        if !headers.is_empty() {
            implementations(ctx, &headers, &qualified, &mut result);
            for id in &result {
                let (path, _) = id.rsplit_once("::")?;
                if path != ctx.file.path && !ctx.imports.contains(path) {
                    signatures.extend(
                        declarations(ctx, path, leaf)
                            .into_iter()
                            .filter(|e| e.name == qualified)
                            .map(|e| e.signature),
                    );
                }
            }
        }
        if signatures.len() > 1 {
            return Some(BTreeSet::new());
        }
        if !signatures.is_empty() || !result.is_empty() || scope.is_none() || member.is_some() {
            break;
        }
        scope = scope.and_then(|s| s.rsplit_once('.')).map(|(s, _)| s);
    }
    Some(result)
}

fn literal<'s>(node: Node, source: &'s str) -> Option<&'s str> {
    let value = text(node, source);
    match node.kind() {
        "string_literal" if !value.contains('\\') => value.strip_prefix('"')?.strip_suffix('"'),
        "raw_string_literal" => nodes(node)
            .find(|child| child.kind() == "raw_string_content")
            .map(|child| text(child, source)),
        _ => None,
    }
}

fn open_mode(flags: Node, source: &str) -> &'static str {
    let mut mode = None;
    let mut modifies = false;
    for node in nodes(flags).filter(|n| !n.is_extra()) {
        match node.kind() {
            "binary_expression"
                if node
                    .child_by_field_name("operator")
                    .is_some_and(|op| text(op, source) == "|") => {}
            "parenthesized_expression" => (),
            "identifier" => match text(node, source) {
                "O_RDONLY" if mode.is_none() => mode = Some("fs.read"),
                "O_WRONLY" if mode.is_none() => mode = Some("fs.write"),
                "O_CREAT" | "O_TRUNC" | "O_APPEND" => modifies = true,
                "O_CLOEXEC" | "O_EXCL" | "O_NONBLOCK" | "O_NOFOLLOW" => (),
                _ => return "fs.unknown",
            },
            _ => return "fs.unknown",
        }
    }
    match mode {
        Some("fs.read") if modifies => "fs.unknown",
        Some(action) => action,
        None => "fs.unknown",
    }
}

fn classify(node: Node, source: &str) -> Option<Effect> {
    let function = node.child_by_field_name("function")?;
    let args = node.child_by_field_name("arguments")?;
    let call = text(function, source)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let normalized = call.replace(' ', "");
    let name = normalized.strip_prefix("::").unwrap_or(&normalized);
    let argument = |index| {
        if node.has_error() {
            return None;
        }
        let mut cursor = args.walk();
        let arg = args
            .named_children(&mut cursor)
            .filter(|n| !n.is_extra())
            .nth(index);
        arg
    };
    let arg = |index| literal(argument(index)?, source);
    let (operation, resource) = match name {
        "sqlite3_exec" | "mysql_query" | "PQexec" | "PQexecParams" => arg(1)
            .map(classify_sql)
            .unwrap_or_else(|| ("db.unknown".into(), None)),
        _ => {
            let action = match name {
                "fopen" | "std::fopen" | "freopen" | "std::freopen" => match arg(1) {
                    Some("r" | "rb") => "fs.read",
                    Some("w" | "wb" | "a" | "ab" | "wx" | "wbx") => "fs.write",
                    _ => "fs.unknown",
                },
                "open" => argument(1).map_or("fs.unknown", |flags| open_mode(flags, source)),
                "std::ifstream" if argument(1).is_none() => "fs.read",
                "std::ofstream" if argument(1).is_none() => "fs.write",
                "std::fstream" | "std::ifstream" | "std::ofstream" => "fs.unknown",
                "opendir" | "std::filesystem::exists" | "std::filesystem::file_size" => "fs.read",
                "remove" | "std::remove" if argument(1).is_none() => "fs.write",
                "unlink"
                | "mkdir"
                | "rmdir"
                | "std::filesystem::remove"
                | "std::filesystem::remove_all"
                | "std::filesystem::create_directory"
                | "std::filesystem::create_directories" => "fs.write",
                _ => return None,
            };
            (action.to_owned(), arg(0).map(str::to_owned))
        }
    };
    Some(Effect {
        line: node.start_position().row + 1,
        column: node.start_position().column + 1,
        operation,
        resource,
        call,
    })
}

pub(crate) fn effects(language: &str, source: &str) -> Vec<Effect> {
    let Some(tree) = parse(language, source) else {
        return vec![];
    };
    nodes(tree.root_node())
        .filter(|n| n.kind() == "call_expression")
        .filter_map(|node| classify(node, source))
        .collect()
}
