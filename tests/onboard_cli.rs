use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

fn repo() -> TempDir {
    let root = tempfile::tempdir_in(".").unwrap();
    git(root.path(), &["init", "-q"]);
    root
}

fn git(root: &Path, args: &[&str]) {
    assert!(Command::new("git")
        .current_dir(root)
        .args(args)
        .status()
        .unwrap()
        .success());
}

fn cli(root: &Path, args: &[&str], exit: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .args(args)
        .args(["--json", "--root"])
        .arg(root)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(exit), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn setup_is_repeatable_and_does_not_accept_or_replace_anything() {
    let dir = repo();
    let root = dir.path();
    let skill = root.join(".agents/skills/vitrifi/SKILL.md");
    let hook = root.join(".git/hooks/pre-commit");
    assert_eq!(cli(root, &["doctor"], 0)["agent_skill_present"], false);
    assert!(!skill.exists());
    cli(root, &["setup"], 0);
    assert!(fs::read_to_string(&skill)
        .unwrap()
        .contains("vitrifi contract"));
    assert!(!hook.exists());
    fs::write(&skill, "custom instructions").unwrap();
    cli(root, &["setup", "--hooks"], 0);
    assert!(fs::read_to_string(&hook).unwrap().contains("vitrifi vet"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(hook.metadata().unwrap().permissions().mode() & 0o111, 0);
    }
    fs::write(&hook, "custom script").unwrap();
    assert_eq!(cli(root, &["setup", "--hooks"], 0)["created"], json!([]));
    assert_eq!(fs::read_to_string(skill).unwrap(), "custom instructions");
    assert_eq!(fs::read_to_string(hook).unwrap(), "custom script");
    assert!(!root.join("vitrifi.lock").exists());
}

#[test]
fn setup_does_not_override_custom_hook_configuration() {
    let dir = repo();
    let root = dir.path();
    git(root, &["config", "core.hooksPath", ".custom"]);
    cli(root, &["setup", "--hooks"], 2);
    assert!(!root.join(".custom").exists());
    assert!(!root.join(".git/hooks/pre-commit").exists());
    assert!(!root.join(".agents").exists());
}

#[test]
fn scan_then_draft_scoped_literal_ownership_without_inventing_behavior() {
    let dir = repo();
    let root = dir.path();
    let app = root.join("2-orders");
    fs::create_dir(&app).unwrap();
    fs::write(app.join("[id].py"), "def f(): pass\n").unwrap();
    fs::write(app.join("ignore.py"), "invalid python!").unwrap();
    fs::write(root.join(".gitignore"), "ignore.py\n").unwrap();
    fs::write(root.join("outside.rs"), "fn main() {}\n").unwrap();
    let languages = cli(root, &["languages"], 0);
    assert!(languages["languages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["language"] == "rust"));
    assert_eq!(
        cli(root, &["scan"], 0)["languages"],
        json!({"python":1,"rust":1})
    );
    let files = json!(["2-orders/[id].py"]);
    assert_eq!(cli(root, &["scan", "2-orders"], 0)["files"], files);
    let feature = app.join("feature.vitrifi");
    assert!(!feature.exists());
    assert_eq!(cli(root, &["draft", "2-orders"], 0)["files"], files);
    let program =
        vitrifi::compiler::compile(root, Some(Path::new("2-orders/feature.vitrifi"))).unwrap();
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    assert_eq!(program.host_files.len(), 1);
    assert_eq!(program.host_files[0].path, "2-orders/[id].py");
    assert_eq!(program.modules[0].declarations.len(), 1);
    fs::write(&feature, "my changes").unwrap();
    cli(root, &["draft", "2-orders/[id].py"], 2);
    assert_eq!(fs::read_to_string(feature).unwrap(), "my changes");
}

#[cfg(unix)]
#[test]
fn refuse_linked_destinations_and_traversal() {
    use std::os::unix::fs::symlink;
    let dir = repo();
    let root = dir.path();
    let outside = repo();
    symlink(outside.path(), root.join(".agents")).unwrap();
    cli(root, &["setup"], 2);
    cli(root, &["skill", "install"], 2);
    cli(root, &["skill", "uninstall"], 2);
    assert!(!outside.path().join("skills").exists());
    fs::write(outside.path().join("a.py"), "x=1").unwrap();
    cli(root, &["draft", ".agents"], 2);
    cli(root, &["draft", ".."], 2);
    assert!(!outside.path().join("feature.vitrifi").exists());
}

#[test]
fn skill_preview_install_and_remove_are_local_and_repeatable() {
    let dir = repo();
    let root = dir.path();
    let path = root.join(".agents/skills/vitrifi/SKILL.md");
    let content = cli(root, &["skill", "show"], 0)["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        cli(root, &["skill", "list"], 0)["skills"][0]["status"],
        "absent"
    );
    cli(root, &["skill", "install", "--dry-run"], 0);
    assert!(!root.join(".agents").exists());
    cli(root, &["skill", "install"], 0);
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
    cli(root, &["skill", "uninstall", "--dry-run"], 0);
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
    cli(root, &["skill", "uninstall"], 0);
    cli(root, &["skill", "uninstall"], 0);
    assert!(!path.exists());
    assert!(!root.join(".git/hooks/pre-commit").exists());
}

#[test]
fn skill_never_overwrites_or_removes_a_modified_file() {
    let dir = repo();
    let root = dir.path();
    cli(root, &["setup"], 0);
    let path = root.join(".agents/skills/vitrifi/SKILL.md");
    let mut modified = fs::read(&path).unwrap();
    modified.push(b'\n');
    fs::write(&path, &modified).unwrap();
    cli(root, &["skill", "install"], 0);
    cli(root, &["skill", "uninstall", "--dry-run"], 2);
    cli(root, &["skill", "uninstall"], 2);
    assert_eq!(fs::read(&path).unwrap(), modified);
}

#[test]
fn hook_preview_install_drift_and_removal_are_local() {
    let dir = repo();
    let root = dir.path();
    let path = root.join(".git/hooks/pre-commit");
    assert_eq!(
        cli(root, &["hook", "list"], 0)["hooks"][0]["status"],
        "absent"
    );
    assert_eq!(
        cli(root, &["hook", "install", "--dry-run"], 0)["status"],
        "would install"
    );
    assert!(!path.exists());
    cli(root, &["hook", "install"], 0);
    assert_eq!(cli(root, &["doctor"], 0)["hook_status"], "installed");
    let original = fs::read(&path).unwrap();
    cli(root, &["hook", "uninstall", "--dry-run"], 0);
    assert_eq!(fs::read(&path).unwrap(), original);
    cli(root, &["hook", "uninstall"], 0);
    cli(root, &["hook", "uninstall"], 0);
    assert!(!path.exists());
    assert!(!root.join(".agents").exists());
    fs::write(&path, "custom").unwrap();
    cli(root, &["hook", "install"], 0);
    assert_eq!(cli(root, &["doctor"], 0)["hook_status"], "modified");
    cli(root, &["hook", "uninstall", "--dry-run"], 2);
    cli(root, &["hook", "uninstall"], 2);
    assert_eq!(fs::read(&path).unwrap(), b"custom");
    git(root, &["config", "core.hooksPath", ".custom"]);
    assert_eq!(
        cli(root, &["hook", "list"], 0)["hooks"][0]["status"],
        "unavailable"
    );
    cli(root, &["hook", "install", "--dry-run"], 2);
    cli(root, &["hook", "uninstall"], 2);
    assert!(!root.join(".custom").exists());
}

#[cfg(unix)]
#[test]
fn hooks_detect_mode_drift_and_reject_symlinks() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = repo();
    let root = dir.path();
    let path = root.join(".git/hooks/pre-commit");
    cli(root, &["setup", "--hooks"], 0);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(cli(root, &["doctor"], 0)["hook_status"], "not executable");
    cli(root, &["hook", "uninstall"], 0);
    symlink("missing", &path).unwrap();
    assert_eq!(cli(root, &["doctor"], 0)["hook_status"], "unavailable");
    cli(root, &["hook", "install"], 2);
    cli(root, &["hook", "uninstall"], 2);
    assert!(path.is_symlink());
}

#[cfg(unix)]
#[test]
fn doctor_probes_workflow_inputs_without_running_project_tools() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repo();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("src/main/java")).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    for file in [
        "pom.xml",
        "src/main/java/Leaf.java",
        "A.workflow.vitrifi",
        "A.target.vitrifi",
        "local.jar",
    ] {
        fs::write(root.join(file), "").unwrap();
    }
    fs::write(
        root.join("target/vitrifi-classpath.txt"),
        "local.jar:missing.jar",
    )
    .unwrap();
    for file in ["java", "javac", "mvn", "mvnw", ".git/hooks/pre-commit"] {
        let path = root.join(file);
        fs::write(&path, "#!/bin/sh\ntouch ran\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .current_dir(&root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .env_remove("JAVA_HOME")
        .env_remove("VITRIFI_JAVA")
        .env("VITRIFI_JAVA_ANALYZER", "local.jar")
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["workflow_count"], 1);
    assert_eq!(result["target_count"], 1);
    assert_eq!(result["java"]["classpath"]["missing"], 1);
    assert_eq!(result["java"]["analyzer_present"], true);
    assert_eq!(result["java"]["maven_available"], true);
    assert!(result["next"].as_str().unwrap().contains("workflow lint"));
    assert!(!root.join("ran").exists());
    assert_eq!(
        cli(&root, &["scan"], 0)["workflows"],
        json!(["A.workflow.vitrifi"])
    );
}
