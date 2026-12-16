//! Brownfield inventory and opt-in local setup. Never execute repository code.
mod install;

use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};
use vitrifi::{compiler, host, parser};

fn scope(root: &Path, entry: Option<&Path>) -> Result<PathBuf, String> {
    let path = entry.unwrap_or(Path::new(""));
    let relative = if path.is_absolute() {
        path.strip_prefix(root)
            .map_err(|_| "Path must be inside --root")?
    } else {
        path
    };
    let mut clean = PathBuf::new();
    for part in relative.components() {
        match part {
            Component::CurDir => (),
            Component::Normal(p) => clean.push(p),
            _ => return Err("Use a repository path without traversal".into()),
        }
    }
    let full = root.join(&clean);
    if full
        .canonicalize()
        .map_err(|e| format!("Cannot inspect {}: {e}", full.display()))?
        != full
    {
        return Err("Symlinked paths are not supported".into());
    }
    Ok(clean)
}

#[derive(Default)]
struct Inventory {
    languages: BTreeMap<&'static str, usize>,
    sources: Vec<String>,
    specs: Vec<String>,
}

fn inventory(root: &Path, scope: &Path) -> Result<Inventory, String> {
    let mut result = Inventory::default();
    for path in compiler::repository_files(root)? {
        if !Path::new(&path).starts_with(scope) {
            continue;
        }
        if let Some(language) = host::language_for(&path) {
            *result.languages.entry(language).or_default() += 1;
            result.sources.push(path);
        } else if path.ends_with(".vitrifi") {
            result.specs.push(path);
        }
    }
    Ok(result)
}

fn draft(root: &Path, scope: &Path, files: &[String]) -> Result<Value, String> {
    if files.is_empty() {
        return Err("No supported source files in scope; see `vitrifi languages`".into());
    }
    let dir = if root.join(scope).is_dir() {
        scope
    } else {
        scope.parent().unwrap_or(Path::new(""))
    };
    let output = dir.join("feature.vitrifi");
    if install::exists(root, &output)? {
        return Err(format!(
            "{} already exists; no changes made",
            output.display()
        ));
    }
    let mut name = "Draft".to_owned();
    for part in dir.iter() {
        let segment = part.to_str().ok_or("Expected UTF-8 path")?;
        // The compiler prepends the module directory to each glob verbatim.
        if segment.contains(['*', '?', '[', ']', '{', '}', '\\']) {
            return Err("Draft directory contains glob characters".into());
        }
        name.push_str("._");
        name.extend(
            segment
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }),
        );
    }
    let mut patterns = vec![];
    for file in files {
        compiler::read_inside(root, file)?;
        let local = Path::new(file)
            .strip_prefix(dir)
            .map_err(|e| e.to_string())?;
        let pattern = globset::escape(local.to_str().ok_or("Expected UTF-8 path")?);
        patterns.push(serde_json::to_string(&pattern).unwrap());
    }
    let source = format!(
        r#"// Draft: review file ownership and allowed imports before adoption.
feature {name} {{
  boundary Implementation [
    {}
  ] allows [];
}}
"#,
        patterns.join(",\n    ")
    );
    if source.len() > 2_000_000 {
        return Err("Draft exceeds 2 MB; choose a smaller directory".into());
    }
    parser::parse(&compiler::slash(&output), &source)
        .map_err(|_| "Invalid draft; no files written")?;
    install::create(root, &output, &source, false)?;
    Ok(json!({
        "created": output,
        "feature": name,
        "files": files,
        "next": "Review ownership and permitted imports, then run vitrifi vet. No behavior or effects have been inferred."
    }))
}

pub fn run(
    command: &str,
    root: &Path,
    entry: Option<&Path>,
    hooks: bool,
    json: bool,
) -> Result<u8, String> {
    let result = match command {
        "languages" => {
            let languages: Vec<_> = host::LANGUAGES
                .iter()
                .map(|(language, extensions)| json!({"language":language,"extensions":extensions}))
                .collect();
            json!({"languages":languages,"scope":"Native syntax adapters; not a guarantee of runtime or framework support."})
        }
        "setup" => {
            let (created, preserved) = install::setup(root, hooks)?;
            json!({"created":created,"preserved":preserved,"next":"Run vitrifi doctor and vitrifi scan. Existing files were left untouched; no pins accepted."})
        }
        "scan" | "doctor" | "draft" => {
            let path = scope(root, entry)?;
            let found = inventory(root, &path)?;
            let next = if found.sources.is_empty() {
                "Check supported extensions with vitrifi languages."
            } else if found.specs.is_empty() {
                "Choose a small directory and run vitrifi draft DIR."
            } else {
                "Run vitrifi map to inspect ownership."
            };
            match command {
                "draft" => draft(root, &path, &found.sources)?,
                "scan" => {
                    json!({
                        "languages": found.languages,
                        "source_count": found.sources.len(),
                        "files": found.sources,
                        "specs": found.specs,
                        "next": next
                    })
                }
                _ => {
                    let git = root.join(".git");
                    let hook = git.is_dir() && install::exists(root, Path::new(install::HOOK))?;
                    json!({
                        "version": env!("CARGO_PKG_VERSION"),
                        "git_root": git.exists(),
                        "agent_skill_present": install::exists(root, Path::new(install::SKILL))?,
                        "default_pre_commit_present": hook,
                        "lock_present": install::exists(root, Path::new("vitrifi.lock"))?,
                        "languages": found.languages,
                        "source_count": found.sources.len(),
                        "spec_count": found.specs.len(),
                        "next": next
                    })
                }
            }
        }
        _ => return Err(format!("Unknown onboarding command: {command}")),
    };
    if json {
        println!("{result}");
    } else {
        for (key, value) in result.as_object().unwrap() {
            match value {
                Value::Array(entries) if !entries.is_empty() => {
                    println!("{key}:");
                    for entry in entries {
                        if let Some(language) = entry.get("language") {
                            println!("  {}: {}", language.as_str().unwrap(), entry["extensions"]);
                        } else {
                            println!("  {}", entry.as_str().unwrap().escape_debug());
                        }
                    }
                }
                Value::String(s) => println!("{key}: {}", s.escape_debug()),
                _ => println!("{key}: {value}"),
            }
        }
    }
    Ok(0)
}

pub fn skill(root: &Path, entry: Option<&Path>, dry_run: bool, json: bool) -> Result<u8, String> {
    use install::{CONTENT, SKILL};
    let Some(action @ ("list" | "show" | "install" | "uninstall")) = entry.and_then(Path::to_str)
    else {
        return Err("Usage: vitrifi skill list|show|install|uninstall [--dry-run]".into());
    };
    if action == "show" {
        if json {
            println!(
                "{}",
                json!({"name":"vitrifi", "path":SKILL, "content":CONTENT})
            );
        } else {
            print!("{CONTENT}");
        }
        return Ok(0);
    }
    let state = install::skill_state(root)?;
    let status = match (action, state) {
        ("install", "absent") if dry_run => "would install",
        ("install", "absent") => {
            install::create(root, Path::new(SKILL), CONTENT, false)?;
            "installed"
        }
        ("uninstall", "modified") => return Err(format!("Refusing to remove modified {SKILL}")),
        ("uninstall", "installed") if dry_run => "would uninstall",
        ("uninstall", "installed") => {
            std::fs::remove_file(root.join(SKILL))
                .map_err(|e| format!("Cannot remove {SKILL}: {e}"))?;
            "uninstalled"
        }
        ("install", "modified") => "preserved modified file",
        _ => state,
    };
    if json {
        let item = json!({"name":"vitrifi", "path":SKILL, "status":status});
        let result = if action == "list" {
            json!({"skills":[item]})
        } else {
            json!({"action":action,"dry_run":dry_run,"status":status,"path":SKILL})
        };
        println!("{result}");
    } else {
        println!("vitrifi: {status} ({SKILL})");
    }
    Ok(0)
}
