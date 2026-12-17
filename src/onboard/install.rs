use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
    process::Command,
};
use tempfile::NamedTempFile;

pub const SKILL: &str = ".agents/skills/vitrifi/SKILL.md";
pub const CONTENT: &str = include_str!("skill.md");
pub const HOOK: &str = ".git/hooks/pre-commit";
pub const SCRIPT: &str =
    "#!/bin/sh\n# Vitrifi: check the working tree, not just staged changes.\nexec vitrifi vet\n";

fn hook_directory(root: &Path) -> Result<(), String> {
    let git = root.join(".git");
    if !git.is_dir() || git.is_symlink() {
        return Err("Managed hooks require a Git root with a local .git directory; in linked worktrees configure `vitrifi vet` manually".into());
    }
    let config = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "core.fsmonitor=false",
            "config",
            "--get",
            "core.hooksPath",
        ])
        .output()
        .map_err(|e| format!("Cannot inspect Git configuration: {e}"))?;
    if config.status.success() {
        return Err(
            "Custom core.hooksPath is configured; add `vitrifi vet` to your hook manager manually"
                .into(),
        );
    }
    if config.status.code() != Some(1) {
        return Err("Cannot determine core.hooksPath; check Git configuration".into());
    }
    let path = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "core.fsmonitor=false",
            "rev-parse",
            "--git-path",
            "hooks/pre-commit",
        ])
        .output()
        .map_err(|e| format!("Cannot locate Git hooks: {e}"))?;
    let dest = std::str::from_utf8(&path.stdout)
        .map_err(|e| e.to_string())?
        .trim_end_matches(['\n', '\r']);
    if !path.status.success() || root.join(dest) != root.join(HOOK) {
        return Err("--hooks requires the default local Git hooks directory; custom hooks paths are left untouched".into());
    }
    Ok(())
}

// Reject links at every level, including dangling links. Never chmod a user's file.
pub fn exists(root: &Path, relative: &Path) -> Result<bool, String> {
    let mut path = root.to_path_buf();
    for part in relative.components() {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() && path != root.join(relative) => (),
            Ok(m) if m.is_file() && path == root.join(relative) => return Ok(true),
            Ok(_) => {
                return Err(format!(
                    "Refusing symlink or unexpected file type: {}",
                    path.display()
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(format!("Cannot inspect {}: {e}", path.display())),
        }
    }
    Ok(false)
}

pub fn create(root: &Path, relative: &Path, text: &str, executable: bool) -> Result<(), String> {
    let destination = root.join(relative);
    let parent = destination.parent().ok_or("Missing output directory")?;
    let write = || -> io::Result<()> {
        fs::create_dir_all(parent)?;
        if parent.canonicalize()? != parent {
            return Err(io::Error::other("symlinked output directory"));
        }
        let mut file = NamedTempFile::new_in(parent)?;
        file.write_all(text.as_bytes())?;
        #[cfg(unix)]
        if executable {
            use std::os::unix::fs::PermissionsExt;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        file.persist_noclobber(&destination)?;
        Ok(())
    };
    write().map_err(|e| format!("Cannot create {}: {e}", relative.display()))
}

pub fn setup(root: &Path, hooks: bool) -> Result<(Vec<&'static str>, Vec<&'static str>), String> {
    let mut files = vec![(SKILL, CONTENT)];
    if hooks {
        hook_directory(root)?;
        files.push((HOOK, SCRIPT));
    }
    let mut pending = vec![];
    let mut preserved = vec![];
    for (path, content) in files {
        if exists(root, Path::new(path))? {
            preserved.push(path);
        } else {
            pending.push((path, content));
        }
    }
    let mut created = vec![];
    for (path, content) in pending {
        create(root, Path::new(path), content, path == HOOK)?;
        created.push(path);
    }
    Ok((created, preserved))
}

pub fn skill_state(root: &Path) -> Result<&'static str, String> {
    state(root, SKILL, CONTENT)
}

pub fn hook_state(root: &Path) -> Result<&'static str, String> {
    hook_directory(root)?;
    state(root, HOOK, SCRIPT)
}

fn state(root: &Path, path: &str, template: &str) -> Result<&'static str, String> {
    if !exists(root, Path::new(path))? {
        return Ok("absent");
    }
    let mut bytes = Vec::new();
    fs::File::open(root.join(path))
        .and_then(|f| f.take(template.len() as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("Cannot inspect {path}: {e}"))?;
    if bytes != template.as_bytes() {
        return Ok("modified");
    }
    #[cfg(unix)]
    if path == HOOK && !executable(&root.join(path)) {
        return Ok("not executable");
    }
    Ok("installed")
}

pub fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}
