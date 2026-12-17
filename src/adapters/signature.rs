use crate::derived_model::SourceParameter;

// HostSymbol supplies the declaration header with the body removed. Keep type
// expressions opaque and split only at top-level parameter delimiters.
fn parameters(text: &str) -> Vec<&str> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escape = false;
    text.split(|c| {
        if escape {
            escape = false;
        } else if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            escape = c == '\\';
        } else {
            match c {
                '"' | '`' => quote = Some(c),
                '(' | '[' | '<' | '{' => depth += 1,
                ')' | ']' | '>' | '}' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => return true,
                _ => (),
            }
        }
        false
    })
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect()
}

fn annotation(text: &str) -> String {
    match text.trim() {
        "" => "?".into(),
        ty => ty.into(),
    }
}

fn prefix_type(text: &str) -> &str {
    let mut result = text.trim();
    while let Some((word, rest)) = result.split_once(' ') {
        if !matches!(
            word,
            "static"
                | "inline"
                | "extern"
                | "public"
                | "private"
                | "protected"
                | "internal"
                | "virtual"
                | "override"
                | "async"
                | "unsafe"
                | "constexpr"
                | "abstract"
                | "sealed"
        ) {
            break;
        }
        result = rest.trim_start();
    }
    result
}

/// Native annotation spellings, without attempting inference or type checking.
pub fn signature(language: &str, signature: &str) -> (Vec<SourceParameter>, String) {
    let mut header = signature.trim();
    if language == "go" && header.starts_with("func (") {
        header = header
            .split_once(')')
            .map_or(header, |(_, rest)| rest.trim());
    }
    if matches!(language, "javascript" | "typescript") && header.contains("=>") {
        header = header.split_once("=>").unwrap().0.trim_end();
        if let Some((_, value)) = header.split_once('=') {
            header = value.trim();
        }
    }
    let (prefix, args, suffix) = if let Some((prefix, rest)) = header.split_once('(') {
        let mut depth = 1usize;
        let close = rest
            .char_indices()
            .find_map(|(index, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => (),
                }
                (depth == 0).then_some(index)
            })
            .unwrap_or(rest.len());
        (
            prefix.trim(),
            &rest[..close],
            rest.get(close + 1..).unwrap_or("").trim(),
        )
    } else if language == "ruby" {
        (
            "",
            header
                .trim_start_matches("def ")
                .split_once(' ')
                .map_or("", |(_, args)| args),
            "",
        )
    } else if matches!(language, "javascript" | "typescript") && signature.contains("=>") {
        ("", header.trim_start_matches("async "), "")
    } else {
        (header, "", "")
    };
    let result = match language {
        "c" | "cpp" | "csharp" => {
            let ty = prefix
                .rsplit_once(' ')
                .map_or("", |(ty, _)| prefix_type(ty));
            let pointers = prefix
                .rsplit(' ')
                .next()
                .unwrap_or("")
                .chars()
                .take_while(|c| matches!(c, '*' | '&'))
                .collect::<String>();
            annotation(&format!("{ty}{pointers}"))
        }
        "go" => annotation(suffix),
        "rust" | "python" => annotation(suffix.strip_prefix("->").unwrap_or("")),
        _ => annotation(suffix.strip_prefix(':').unwrap_or("")),
    };
    let mut params = Vec::new();
    for raw in parameters(args) {
        let arg = raw.split_once('=').map_or(raw, |(left, _)| left).trim();
        if matches!(arg, "*" | "/")
            || (language == "python" && params.is_empty() && matches!(arg, "self" | "cls"))
            || (language == "rust" && matches!(arg, "self" | "&self" | "&mut self" | "mut self"))
            || (matches!(language, "c" | "cpp") && arg == "void")
        {
            continue;
        }
        let (name, ty) = match language {
            "go" => arg.split_once(' ').unwrap_or((arg, "")),
            "c" | "cpp" | "csharp" | "php" => {
                let name = arg
                    .rsplit(' ')
                    .next()
                    .unwrap_or(arg)
                    .trim_start_matches(['*', '&']);
                (name, arg.strip_suffix(name).unwrap_or(""))
            }
            "ruby" => (arg.trim_end_matches(':'), ""),
            _ => arg.split_once(':').unwrap_or((arg, "")),
        };
        params.push(SourceParameter {
            name: name
                .trim()
                .trim_start_matches(['*', '$'])
                .trim_end_matches('?')
                .into(),
            annotation: annotation(ty),
        });
    }
    if language == "go" {
        let mut ty = "?".to_string();
        for param in params.iter_mut().rev() {
            if param.annotation == "?" {
                param.annotation.clone_from(&ty);
            } else {
                ty.clone_from(&param.annotation);
            }
        }
    }
    (params, result)
}
