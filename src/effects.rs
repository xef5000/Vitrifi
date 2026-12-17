//! Syntactic evidence from a bounded catalog, not resolved runtime call targets.
mod sql;
pub use sql::classify_sql;

use serde::Serialize;
use tree_sitter::{Language, Node, Parser};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Effect {
    pub line: usize,
    pub column: usize,
    pub operation: String,
    pub resource: Option<String>,
    pub call: String,
}

/// Return matching call sites in source order. No matches is not a purity claim.
pub fn analyze(language: &str, source: &str) -> Vec<Effect> {
    let grammar: Language = match language {
        "cpp" | "c" => return crate::adapters::cpp::effects(language, source),
        "csharp" | "kotlin" => return crate::adapters::managed::effects(language, source),
        "python" => tree_sitter_python::LANGUAGE.into(),
        "javascript" => tree_sitter_javascript::LANGUAGE.into(),
        "typescript" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
        "go" => tree_sitter_go::LANGUAGE.into(),
        "rust" => tree_sitter_rust::LANGUAGE.into(),
        _ => return Vec::new(),
    };
    let mut parser = Parser::new();
    if parser.set_language(&grammar).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(source, None) else {
        return Vec::new();
    };
    let mut effects = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if matches!(node.kind(), "call" | "call_expression" | "macro_invocation") {
            if let Some(effect) = classify_call(language, source, node) {
                effects.push(effect);
            }
        }
        for index in (0..node.named_child_count()).rev() {
            if let Some(child) = node.named_child(index) {
                stack.push(child);
            }
        }
    }
    effects
}

fn literal<'a>(source: &'a str, node: Node) -> Option<&'a str> {
    if node.has_error()
        || !matches!(
            node.kind(),
            "string"
                | "string_literal"
                | "template_string"
                | "interpreted_string_literal"
                | "raw_string_literal"
        )
    {
        return None;
    }
    let raw = source.get(node.byte_range())?;
    if let Some(rest) = raw.strip_prefix('r') {
        let hashes = &rest[..rest.len() - rest.trim_start_matches('#').len()];
        return rest
            .strip_prefix(hashes)?
            .strip_prefix('"')?
            .strip_suffix(hashes)?
            .strip_suffix('"');
    }
    if raw.contains('\\') || (node.kind() == "template_string" && raw.contains("${")) {
        return None;
    }
    ["\"\"\"", "'''", "\"", "'", "`"]
        .iter()
        .find_map(|quote| raw.strip_prefix(quote)?.strip_suffix(quote))
}

fn classify_call(language: &str, source: &str, node: Node) -> Option<Effect> {
    let is_macro = node.kind() == "macro_invocation";
    let function = node.child_by_field_name(if is_macro { "macro" } else { "function" })?;
    // The TypeScript grammar can attach await to the callee of a generic call.
    let function = if function.kind() == "await_expression" {
        function.named_child(0)?
    } else {
        function
    };
    let callee = source.get(function.byte_range())?;
    // Never copy receiver expressions (which could contain argument data) into evidence.
    if !callee
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '$' | '?'))
    {
        return None;
    }
    let mut call = callee.to_owned();
    let args = if is_macro {
        call.push('!');
        node.named_child(1)?
    } else {
        node.child_by_field_name("arguments")?
    };
    let argument = |index| {
        if node.has_error() {
            return None;
        }
        let mut cursor = args.walk();
        let child = args
            .named_children(&mut cursor)
            .filter(|n| !n.is_extra())
            .nth(index)?;
        if is_macro && !matches!(child.next_sibling()?.kind(), "," | ")" | "]" | "}") {
            return None;
        }
        Some(child)
    };
    let arg = |index| literal(source, argument(index)?);
    let canonical = call.replace("?.", ".");
    let name = canonical.as_str();
    let method = name.rsplit('.').next()?;
    let (operation, resource) = if let Some(index) = sql_argument(language, name, method) {
        match arg(index).and_then(sql::classify) {
            Some((op, table)) => (op, Some(table)),
            None => ("db.unknown", None),
        }
    } else {
        let mode = || match argument(1) {
            None if argument(0)
                .is_some_and(|n| n.kind() != "list_splat" && n.kind() != "dictionary_splat") =>
            {
                Some("r")
            }
            Some(keyword) if keyword.kind() == "keyword_argument" => {
                let key = source.get(keyword.child_by_field_name("name")?.byte_range())?;
                if key != "mode" {
                    return None;
                }
                literal(source, keyword.child_by_field_name("value")?)
            }
            _ => arg(1),
        };
        let (op, index) = catalog(language, name, method, mode)?;
        let resource = index.and_then(arg).and_then(|value| {
            if op == "http.request" {
                let path = value.split(['?', '#']).next()?;
                return (!path.contains('@')).then(|| path.to_owned());
            }
            Some(value.to_owned())
        });
        (op, resource)
    };
    Some(Effect {
        line: node.start_position().row + 1,
        column: node.start_position().column + 1,
        operation: operation.into(),
        resource,
        call,
    })
}

fn sql_argument(language: &str, name: &str, method: &str) -> Option<usize> {
    match (language, method) {
        ("python", "execute" | "executemany" | "executescript") => Some(0),
        ("typescript" | "javascript" | "tsx", "query" | "execute" | "executeQuery") => Some(0),
        ("go", "QueryContext" | "QueryRowContext" | "ExecContext") => Some(1),
        ("go", "Query" | "QueryRow" | "Exec") if name.contains('.') => Some(0),
        (
            "rust",
            "query"
            | "query_one"
            | "query_opt"
            | "execute"
            | "execute_batch"
            | "sqlx::query"
            | "sqlx::query!"
            | "sqlx::query_scalar"
            | "sqlx::query_scalar!",
        ) => Some(0),
        ("rust", "sqlx::query_as!") => Some(1),
        _ => None,
    }
}

fn catalog<'a>(
    language: &str,
    name: &str,
    method: &str,
    mode: impl FnOnce() -> Option<&'a str>,
) -> Option<(&'static str, Option<usize>)> {
    let receiver = name
        .rsplit_once('.')
        .map(|(prefix, _)| prefix)
        .unwrap_or("");
    let js = matches!(language, "javascript" | "typescript" | "tsx");
    let op = match (language, name) {
        ("python", "open" | "io.open") => match mode() {
            Some("r" | "rt" | "rb") => "fs.read",
            Some("w" | "wb" | "wt" | "a" | "ab" | "at" | "x" | "xb" | "xt") => "fs.write",
            _ => "fs.unknown",
        },
        ("python", "os.remove" | "os.unlink" | "os.mkdir" | "os.makedirs") => "fs.write",
        ("python", "urllib.request.urlopen")
        | ("go", "http.Get" | "http.Post" | "http.PostForm" | "http.Head")
        | ("rust", "reqwest::get" | "reqwest::blocking::get") => "http.request",
        ("python", _)
            if matches!(receiver, "requests" | "httpx")
                && matches!(
                    method,
                    "get" | "post" | "put" | "patch" | "delete" | "head" | "options"
                ) =>
        {
            "http.request"
        }
        (_, "fetch" | "window.fetch" | "globalThis.fetch" | "axios") if js => "http.request",
        (_, _)
            if js
                && matches!(receiver, "axios" | "http" | "https")
                && matches!(
                    method,
                    "get" | "post" | "put" | "patch" | "delete" | "head" | "request"
                ) =>
        {
            "http.request"
        }
        (_, _) if js && matches!(receiver, "fs" | "fs.promises" | "fsp") => {
            match method.strip_suffix("Sync").unwrap_or(method) {
                "readFile" | "readdir" | "createReadStream" => "fs.read",
                "writeFile" | "appendFile" | "unlink" | "rm" | "mkdir" | "createWriteStream" => {
                    "fs.write"
                }
                _ => return None,
            }
        }
        ("go", "os.ReadFile" | "os.ReadDir" | "os.Open" | "ioutil.ReadFile") => "fs.read",
        ("go", "os.WriteFile" | "os.Create" | "os.Remove" | "os.Mkdir" | "ioutil.WriteFile") => {
            "fs.write"
        }
        (_, _)
            if matches!(receiver, "producer" | "broker" | "publisher" | "channel")
                && matches!(method, "publish" | "Publish" | "send" | "Send") =>
        {
            "message.publish"
        }
        ("rust", _) => match name
            .trim_start_matches("std::")
            .trim_start_matches("tokio::")
        {
            "fs::read" | "fs::read_to_string" | "fs::read_dir" | "fs::File::open"
            | "File::open" => "fs.read",
            "fs::write" | "fs::remove_file" | "fs::create_dir" | "fs::File::create"
            | "File::create" => "fs.write",
            "process::Command::new" | "Command::new" => return Some(("process.spawn", None)),
            _ => return None,
        },
        (
            "python",
            "subprocess.run"
            | "subprocess.Popen"
            | "subprocess.call"
            | "subprocess.check_call"
            | "subprocess.check_output"
            | "os.system",
        )
        | ("go", "exec.Command" | "exec.CommandContext") => return Some(("process.spawn", None)),
        (_, _)
            if js
                && receiver == "child_process"
                && matches!(
                    method,
                    "exec" | "execFile" | "spawn" | "fork" | "execSync" | "spawnSync"
                ) =>
        {
            return Some(("process.spawn", None))
        }
        _ => return None,
    };
    Some((op, Some(0)))
}
