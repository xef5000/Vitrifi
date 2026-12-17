//! Read commit objects directly: never check out or run historical sources.
use super::{Snapshot, LOCK};
use std::{collections::BTreeMap, path::Path, process::Command};

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args([
            "--no-pager",
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "-C",
        ])
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

pub fn merge_base(root: &Path, base: &str) -> Result<String, String> {
    if base.is_empty() || base.starts_with('-') || base.chars().any(char::is_control) {
        return Err("Invalid --base revision".into());
    }
    let revision = git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{base}^{{commit}}"),
        ],
    )?;
    let bases = git(root, &["merge-base", "--all", "HEAD", revision.trim()])
        .map_err(|e| format!("Cannot establish merge base with {base}; fetch full history. {e}"))?;
    if bases.lines().count() != 1 {
        return Err("Expected a unique merge base".into());
    }
    Ok(bases.trim().to_owned())
}

pub fn snapshot<T>(
    root: &Path,
    revision: &str,
    entry: Option<&str>,
    lock: bool,
    convert: fn(&str, &str) -> Result<T, String>,
) -> Result<BTreeMap<String, T>, String> {
    let mut result = BTreeMap::new();
    // Relative paths here are scoped to -C, including when --root is a subdirectory.
    let tree = git(root, &["ls-tree", "-rlz", revision, "--", "."])?;
    for line in tree.split_terminator('\0') {
        let (metadata, path) = line.split_once('\t').ok_or("Invalid Git tree entry")?;
        if !(lock && path == LOCK || super::selected(path, entry)) {
            continue;
        }
        let fields = metadata.split_whitespace().collect::<Vec<_>>();
        let ["100644" | "100755", "blob", oid, size] = fields.as_slice() else {
            return Err(format!("Not a regular file: {path}"));
        };
        if size.parse::<usize>().map_err(|e| e.to_string())? > 2_000_000 {
            return Err(format!("{path} exceeds the 2 MB source limit"));
        }
        let source = git(root, &["cat-file", "blob", oid])?;
        if super::authored(path, &source) {
            result.insert(path.into(), convert(path, &source)?);
        }
    }
    Ok(result)
}

pub fn history(root: &Path, entry: Option<&str>) -> Result<Vec<serde_json::Value>, String> {
    let spec = entry
        .map(|p| format!(":(literal){p}"))
        .unwrap_or_else(|| "*.vitrifi".into());
    let log = git(
        root,
        &[
            "log",
            "--first-parent",
            "--no-show-signature",
            "-z",
            "--format=%H%x00%P%x00%aI%x00%s",
            "HEAD",
            "--",
            &spec,
        ],
    )?;
    let mut result = vec![];
    let mut fields = log.split_terminator('\0');
    while let Some(commit) = fields.next() {
        let parents = fields.next().ok_or("Missing parents")?;
        let date = fields.next().ok_or("Missing commit date")?;
        let subject = fields.next().ok_or("Missing subject")?;
        let before = match parents.split_whitespace().next() {
            Some(parent) => snapshot(root, parent, entry, false, super::document)?,
            None => Snapshot::new(),
        };
        let after = snapshot(root, commit, entry, false, super::document)?;
        let changes = super::changes(&before, &after);
        if !changes.is_empty() {
            result.push(serde_json::json!({"commit":commit,"date":date,"subject":subject,"changes":changes}));
        }
    }
    Ok(result)
}
