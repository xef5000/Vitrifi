//! Lexical Rust paths. Do not fall back to searching every imported module by basename.
use super::Resolve;
use crate::model::{HostFile, HostSymbol};
use std::{collections::BTreeSet, path::Path};
use tree_sitter::Node;

pub(super) fn resolve(ctx: &Resolve<'_>) -> Option<BTreeSet<String>> {
    Some(candidate(ctx).into_iter().collect())
}

fn candidate(ctx: &Resolve<'_>) -> Option<String> {
    let call = ctx.call.replace(' ', "");
    let mut module = Module::current(ctx);
    let owner = ctx
        .symbol
        .name
        .strip_prefix(&module.prefix)?
        .rsplit_once('.')
        .map(|(ty, _)| ty);
    let params = super::signature("rust", &ctx.symbol.signature).0;
    let param = |name: &str| {
        params
            .iter()
            .find(|p| p.name.trim_start_matches("mut ") == name)
    };
    let path = if let Some((receiver, method)) = call.split_once('.') {
        if method.contains('.') {
            return None;
        }
        if receiver == "self" {
            return module.lookup(&format!("{}.{method}", owner?));
        }
        let ty = param(receiver)?
            .annotation
            .trim_start_matches('&')
            .trim_start()
            .trim_start_matches("mut ");
        format!("{ty}::{method}")
    } else if let Some(method) = call.strip_prefix("Self::") {
        return module.lookup(&format!("{}.{method}", owner?));
    } else {
        if param(&call).is_some() {
            return None;
        }
        call
    };
    let mut parts: Vec<_> = path.split("::").collect();
    let binding;
    if !matches!(parts[0], "crate" | "super" | "self") {
        binding = imported(ctx, &module.prefix, parts[0])?;
        if let Some(alias) = &binding {
            if module.lookup(parts[0]).is_some() || module.declaration(parts[0]).is_some() {
                return None;
            }
            parts.splice(..1, alias.split("::"));
        }
    }
    let mut rest = parts.as_slice();
    match rest {
        ["crate", tail @ ..] => {
            module = module.root(ctx)?;
            rest = tail;
        }
        ["self", tail @ ..] => rest = tail,
        _ => {
            while let ["super", tail @ ..] = rest {
                module = module.parent(ctx)?;
                rest = tail;
            }
        }
    }
    while let [head, tail @ ..] = rest {
        if tail.is_empty() {
            return module.lookup(head);
        }
        if module.declaration(head).is_none() {
            return (tail.len() == 1).then(|| module.lookup(&rest.join(".")))?;
        }
        module = module.child(ctx, head)?;
        rest = tail;
    }
    None
}

struct Module<'a> {
    file: &'a HostFile,
    // Inline modules share the file's dotted host symbol namespace.
    prefix: String,
}

impl<'a> Module<'a> {
    fn current(ctx: &Resolve<'a>) -> Self {
        let mut module = Self {
            file: ctx.file,
            prefix: String::new(),
        };
        for part in ctx.symbol.name.split('.') {
            if module.declaration(part).is_none() {
                break;
            }
            module.prefix.push_str(part);
            module.prefix.push('.');
        }
        module
    }

    fn declaration(&self, name: &str) -> Option<&HostSymbol> {
        let qualified = format!("{}{name}", self.prefix);
        self.file
            .symbols
            .iter()
            .find(|s| s.name == qualified && s.signature.split_whitespace().any(|s| s == "mod"))
    }

    fn lookup(&self, name: &str) -> Option<String> {
        let qualified = format!("{}{name}", self.prefix);
        let mut found = self
            .file
            .symbols
            .iter()
            .filter(|s| s.callable && s.name == qualified);
        found.next()?;
        found
            .next()
            .is_none()
            .then(|| format!("{}::{qualified}", self.file.path))
    }

    fn directory(&self) -> &Path {
        let path = Path::new(&self.file.path);
        match path.file_name().and_then(|s| s.to_str()) {
            Some("lib.rs" | "main.rs" | "mod.rs") => path.parent().unwrap(),
            _ => Path::new(self.file.path.trim_end_matches(".rs")),
        }
    }

    fn unique(ctx: &Resolve<'a>, paths: &[&Path]) -> Option<Self> {
        let mut matches = paths
            .iter()
            .filter(|path| path.to_str().is_some_and(|p| ctx.sources.contains_key(p)));
        let path = matches.next()?.to_str()?;
        if matches.next().is_some() {
            return None;
        }
        // Host files follow the source map's repository-path ordering.
        let index = ctx
            .files
            .binary_search_by(|file| file.path.as_str().cmp(path))
            .ok()?;
        let file = &ctx.files[index];
        Some(Self {
            file,
            prefix: String::new(),
        })
    }

    fn root(&self, ctx: &Resolve<'a>) -> Option<Self> {
        if matches!(
            self.file.path.rsplit('/').next(),
            Some("lib.rs" | "main.rs")
        ) {
            return Some(Self {
                file: self.file,
                prefix: String::new(),
            });
        }
        for dir in Path::new(&self.file.path).parent()?.ancestors() {
            let lib = dir.join("lib.rs");
            let main = dir.join("main.rs");
            if ctx.sources.contains_key(lib.to_str()?) || ctx.sources.contains_key(main.to_str()?) {
                return Self::unique(ctx, &[&lib, &main]);
            }
        }
        None
    }

    fn parent(&self, ctx: &Resolve<'a>) -> Option<Self> {
        if !self.prefix.is_empty() {
            let mut prefix = self.prefix.clone();
            prefix.pop();
            prefix.truncate(prefix.rfind('.').map_or(0, |i| i + 1));
            return Some(Self {
                file: self.file,
                prefix,
            });
        }
        let dir = self.directory();
        let parent = dir.parent()?;
        let root = self.root(ctx)?;
        if !parent.starts_with(root.directory()) {
            return None;
        }
        let module = if parent == root.directory() {
            root
        } else {
            Self::unique(ctx, &[&parent.with_extension("rs"), &parent.join("mod.rs")])?
        };
        (module.child(ctx, dir.file_name()?.to_str()?)?.file.path == self.file.path)
            .then_some(module)
    }

    fn child(&self, ctx: &Resolve<'a>, name: &str) -> Option<Self> {
        let declaration = self.declaration(name)?;
        if self
            .file
            .symbols
            .iter()
            .filter(|s| s.name == declaration.name)
            .count()
            != 1
        {
            return None;
        }
        if !self
            .file
            .imports
            .iter()
            .any(|i| i.kind == "mod" && i.module == name && i.line == declaration.line)
        {
            return Some(Self {
                file: self.file,
                prefix: format!("{}{name}.", self.prefix),
            });
        }
        let base = self
            .directory()
            .join(self.prefix.replace('.', "/"))
            .join(name);
        Self::unique(ctx, &[&base.with_extension("rs"), &base.join("mod.rs")])
    }
}

// HostImport records dependencies but deliberately drops alias names. Recover
// only the visible binding, including `use crate::m::{self as x, f as y}`.
fn imported(ctx: &Resolve<'_>, prefix: &str, head: &str) -> Option<Option<String>> {
    let local = ctx.call.split('.').next()?;
    let check_local = !local.contains("::") && ctx.source.contains("let");
    if !check_local && !ctx.file.imports.iter().any(|i| i.kind == "use") {
        return Some(None);
    }
    let tree = ctx.index.trees.get(ctx.file.path.as_str())?;
    let text = |n: Node| &ctx.source[n.byte_range()];
    let mut scope = tree.root_node();
    // Calls are deduplicated by expression, not position. A local binding
    // anywhere in this body can make the expression ambiguous.
    if check_local {
        let mut nodes = vec![scope];
        while let Some(node) = nodes.pop() {
            if node.end_position().row + 1 < ctx.symbol.line
                || node.start_position().row + 1 > ctx.symbol.end_line
            {
                continue;
            }
            if node.kind() == "let_declaration"
                && node.child_by_field_name("pattern").map(text) == Some(local)
            {
                return None;
            }
            let mut cursor = node.walk();
            nodes.extend(node.named_children(&mut cursor));
        }
    }
    for part in prefix.split_terminator('.') {
        scope = (0..scope.named_child_count())
            .filter_map(|i| scope.named_child(i))
            .find(|n| {
                n.kind() == "mod_item" && n.child_by_field_name("name").map(text) == Some(part)
            })?
            .child_by_field_name("body")?;
    }
    let mut matches = Vec::new();
    let mut stack = Vec::new();
    let mut cursor = scope.walk();
    for item in scope
        .named_children(&mut cursor)
        .filter(|n| n.kind() == "use_declaration")
    {
        stack.push((item.child_by_field_name("argument")?, String::new()));
    }
    while let Some((item, base)) = stack.pop() {
        match item.kind() {
            "scoped_use_list" => stack.push((
                item.child_by_field_name("list")?,
                format!("{base}{}::", text(item.child_by_field_name("path")?)),
            )),
            "use_list" => {
                let mut cursor = item.walk();
                stack.extend(
                    item.named_children(&mut cursor)
                        .map(|child| (child, base.clone())),
                );
            }
            "line_comment" | "block_comment" | "use_wildcard" => (),
            _ => {
                let member = text(if item.kind() == "use_as_clause" {
                    item.child_by_field_name("path")?
                } else {
                    item
                });
                let path = if member == "self" && !base.is_empty() {
                    base.trim_end_matches("::").to_owned()
                } else {
                    format!("{base}{member}")
                };
                let name = item
                    .child_by_field_name("alias")
                    .map(text)
                    .unwrap_or(path.rsplit("::").next()?);
                if name == head {
                    matches.push(path.replace(' ', ""));
                }
            }
        }
    }
    (matches.len() <= 1).then(|| matches.pop())
}
