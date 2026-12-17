//! Go identifiers are scoped to a package, while import aliases are file-local.
use super::Resolve;
use crate::model::HostFile;
use std::{collections::BTreeSet, path::Path};
use tree_sitter::Node;

fn text<'a>(node: Node, source: &'a str) -> &'a str {
    &source[node.byte_range()]
}

fn descendants(root: Node) -> impl Iterator<Item = Node> {
    let mut stack = vec![root];
    std::iter::from_fn(move || {
        let node = stack.pop()?;
        for i in (0..node.named_child_count()).rev() {
            stack.push(node.named_child(i).unwrap());
        }
        Some(node)
    })
}

fn imported<'a>(ctx: &'a Resolve, root: Node, alias: &str) -> Option<Vec<&'a HostFile>> {
    // ImportResolver has already selected the files. Match each alias to
    // its own directory rather than searching the union of all imports.
    let module = ctx.sources.get("go.mod").and_then(|manifest| {
        manifest.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next()? == "module").then_some(words.next()?.trim_matches(['"', '`']))
        })
    });
    let mut matched = None;
    let mut cursor = root.walk();
    for spec in root
        .named_children(&mut cursor)
        .filter(|n| n.kind() == "import_declaration")
        .flat_map(descendants)
        .filter(|n| n.kind() == "import_spec")
    {
        let explicit = spec
            .child_by_field_name("name")
            .map(|n| text(n, ctx.source));
        if matches!(explicit, Some("_" | ".")) || explicit.is_some_and(|name| name != alias) {
            continue;
        }
        let path = text(spec.child_by_field_name("path")?, ctx.source).trim_matches(['"', '`']);
        let directory = match module {
            Some(prefix) if prefix == path => "",
            Some(prefix) => {
                let Some(dir) = path.strip_prefix(prefix).and_then(|s| s.strip_prefix('/')) else {
                    continue;
                };
                dir
            }
            None => path,
        };
        let files: Vec<_> = ctx
            .files
            .iter()
            .filter(|f| {
                Path::new(&f.path).parent() == Some(Path::new(directory))
                    && ctx.imports.contains(&f.path)
            })
            .collect();
        let Some(first) = files.first() else { continue };
        if explicit.unwrap_or(first.package.as_deref()?) != alias {
            continue;
        }
        if matched.is_some() || files.iter().any(|f| f.package != first.package) {
            return None;
        }
        matched = Some(files);
    }
    matched
}

fn literal_type(value: Node) -> Option<Node> {
    let mut expr = value.named_child(0)?;
    if value.named_child_count() != 1 {
        return None;
    }
    if expr.kind() == "unary_expression" && expr.child(0)?.kind() == "&" {
        expr = expr.child_by_field_name("operand")?;
    }
    if expr.kind() == "composite_literal" {
        expr.child_by_field_name("type")
    } else {
        None
    }
}

// Host calls carry spelling, not individual offsets. Do not choose between
// multiple bindings (including shadowing inside a block or closure).
fn binding<'a>(decl: Node, source: &'a str, name: &str) -> Option<Option<&'a str>> {
    let mut found = None;
    for node in descendants(decl) {
        let ty = match node.kind() {
            "parameter_declaration"
            | "variadic_parameter_declaration"
            | "var_spec"
            | "const_spec"
            | "type_parameter_declaration" => {
                let mut cursor = node.walk();
                if !node
                    .children_by_field_name("name", &mut cursor)
                    .any(|id| text(id, source) == name)
                {
                    continue;
                }
                match node.kind() {
                    "parameter_declaration" => node.child_by_field_name("type"),
                    "var_spec" => node
                        .child_by_field_name("type")
                        .or_else(|| literal_type(node.child_by_field_name("value")?)),
                    _ => return None,
                }
            }
            "short_var_declaration"
            | "range_clause"
            | "receive_statement"
            | "type_switch_statement" => {
                let Some(left) = node
                    .child_by_field_name("left")
                    .or_else(|| node.child_by_field_name("alias"))
                else {
                    continue;
                };
                if !descendants(left)
                    .any(|id| id.kind() == "identifier" && text(id, source) == name)
                {
                    continue;
                }
                if node.kind() != "short_var_declaration" || left.named_child_count() != 1 {
                    return None;
                }
                literal_type(node.child_by_field_name("right")?)
            }
            _ => continue,
        }?;
        // A nested declaration may not be in scope for all occurrences.
        let owner = std::iter::successors(node.parent(), |n| n.parent()).find(|n| {
            matches!(
                n.kind(),
                "block"
                    | "func_literal"
                    | "function_declaration"
                    | "method_declaration"
                    | "function_type"
                    | "if_statement"
                    | "for_statement"
                    | "expression_switch_statement"
            )
        })?;
        if owner != decl && Some(owner) != decl.child_by_field_name("body") {
            return None;
        }
        let ty = if ty.kind() == "pointer_type" {
            ty.named_child(0)?
        } else {
            ty
        };
        if found.is_some() || !matches!(ty.kind(), "type_identifier" | "qualified_type") {
            return None;
        }
        found = Some(text(ty, source));
    }
    Some(found)
}

fn candidates(ctx: &Resolve) -> Option<BTreeSet<String>> {
    let tree = ctx.index.trees.get(ctx.file.path.as_str())?;
    let root = tree.root_node();
    let mut cursor = root.walk();
    let decl = root.named_children(&mut cursor).find(|n| {
        matches!(n.kind(), "method_declaration" | "function_declaration")
            && n.start_position().row + 1 == ctx.symbol.line
            && n.child_by_field_name("name")
                .is_some_and(|id| ctx.symbol.name.rsplit('.').next() == Some(text(id, ctx.source)))
    })?;
    let local = || {
        ctx.files
            .iter()
            .filter(|f| {
                f.language == "go"
                    && f.package.is_some()
                    && f.package == ctx.file.package
                    && Path::new(&f.path).parent() == Path::new(&ctx.file.path).parent()
                    && (!f.path.ends_with("_test.go") || ctx.file.path.ends_with("_test.go"))
            })
            .collect::<Vec<_>>()
    };
    let (files, symbol) = if let Some((scope, member)) = ctx.call.split_once('.') {
        if let Some(ty) = binding(decl, ctx.source, scope)? {
            let (files, ty) = if let Some((alias, ty)) = ty.split_once('.') {
                if !member.starts_with(char::is_uppercase) {
                    return None;
                }
                (imported(ctx, root, alias)?, ty)
            } else {
                (local(), ty)
            };
            (files, format!("{ty}.{member}"))
        } else {
            if !member.starts_with(char::is_uppercase) {
                return None;
            }
            (imported(ctx, root, scope)?, member.to_owned())
        }
    } else {
        if binding(decl, ctx.source, ctx.call)?.is_some() {
            return None;
        }
        (local(), ctx.call.to_owned())
    };
    Some(
        files
            .into_iter()
            .map(|f| format!("{}::{symbol}", f.path))
            .filter(|id| ctx.ids.contains(id))
            .collect(),
    )
}

pub(super) fn resolve(ctx: &Resolve<'_>) -> Option<BTreeSet<String>> {
    Some(candidates(ctx).unwrap_or_default())
}
