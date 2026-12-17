use super::{install, Inventory};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

// Probe filenames and permissions only. Even a version command can invoke a project wrapper.
fn available(command: &Path) -> bool {
    let probe = |path: &Path| {
        install::executable(path)
            || (cfg!(windows)
                && ["exe", "cmd", "bat"]
                    .iter()
                    .any(|ext| install::executable(&path.with_extension(ext))))
    };
    if command.components().count() > 1 {
        return probe(command);
    }
    env::var_os("PATH")
        .is_some_and(|paths| env::split_paths(&paths).any(|dir| probe(&dir.join(command))))
}

fn classpath(root: &Path, path: &Path) -> Result<Value, String> {
    if !install::exists(root, path)? {
        return Err("missing".into());
    }
    let mut raw = String::new();
    fs::File::open(root.join(path))
        .and_then(|file| file.take(2_000_001).read_to_string(&mut raw))
        .map_err(|_| "unreadable or not UTF-8")?;
    if raw.len() > 2_000_000 {
        return Err("too large to inspect".into());
    }
    let mut entries = 0;
    let mut missing = 0;
    for entry in env::split_paths(raw.trim()).filter(|p| !p.as_os_str().is_empty()) {
        entries += 1;
        if entries > 4096 {
            return Err("too many entries to inspect".into());
        }
        if !fs::metadata(root.join(entry)).is_ok_and(|m| m.is_file() || m.is_dir()) {
            missing += 1;
        }
    }
    Ok(
        json!({"status": if missing == 0 {"present"} else {"incomplete"}, "entries":entries, "missing":missing}),
    )
}

pub(super) fn inspect(
    root: &Path,
    found: &Inventory,
    workflows: usize,
    targets: usize,
    next: &str,
) -> Result<Value, String> {
    let mut advice = Vec::new();
    let git = root.join(".git");
    let hook = install::hook_state(root).unwrap_or_else(|reason| {
        advice.push(reason);
        "unavailable"
    });
    match hook {
        "modified" => advice.push("Existing pre-commit differs from the bundled hook. Review it and integrate `vitrifi vet` manually; it will be preserved.".into()),
        "not executable" => advice.push("Review .git/hooks/pre-commit and restore its executable bit if desired; Git may ignore it.".into()),
        "absent" => advice.push("Optional: preview `vitrifi hook install --dry-run` for working-tree vet checks.".into()),
        _ => (),
    }
    let skill = install::skill_state(root).unwrap_or_else(|reason| {
        advice.push(reason);
        "unavailable"
    });
    match skill {
        "modified" => advice.push(
            "Compare the local skill with `vitrifi skill show`; merge changes manually.".into(),
        ),
        "absent" => advice
            .push("Optional: review `vitrifi skill show` before installing agent guidance.".into()),
        _ => (),
    }
    let options = crate::java_options(&crate::Args::default())?;
    let java = available(&options.java);
    let javac = available(
        &env::var_os("JAVA_HOME")
            .map(|p| PathBuf::from(p).join("bin/javac"))
            .unwrap_or_else(|| "javac".into()),
    );
    let maven = available(Path::new("mvn"));
    let pom = root.join("pom.xml").is_file();
    let analyzer = root.join(&options.analyzer).is_file();
    let sources = found
        .sources
        .iter()
        .any(|file| file.ends_with(".java") && Path::new(file).starts_with(&options.source_root));
    let cp =
        classpath(root, &options.classpath_file).unwrap_or_else(|reason| json!({"status":reason}));
    let relevant = workflows > 0 || found.languages.contains_key("java") || pom;
    if relevant {
        if !java || !javac {
            advice.push(
                "For Java analysis, set JAVA_HOME to a full JDK 21+ and check VITRIFI_JAVA.".into(),
            );
        }
        if !maven {
            advice.push("Install Maven for trusted builds, or supply prebuilt offline inputs. Maven is not required for workflow lint.".into());
        }
        if !sources {
            advice.push("Select a Java module with --root or pass --source-root DIR to Java analysis (default src/main/java).".into());
        }
        if !analyzer {
            advice.push(
                "Supply a trusted analyzer JAR with VITRIFI_JAVA_ANALYZER or --java-analyzer."
                    .into(),
            );
        }
        if cp["status"] != "present" {
            advice.push("Prepare target/vitrifi-classpath.txt and its local dependencies in a trusted build or pass --classpath-file FILE to Java analysis.".into());
        }
    }
    Ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "workflow_count": workflows,
        "target_count": targets,
        "languages": found.languages,
        "source_count": found.sources.len(),
        "spec_count": found.specs.len(),
        "next": next,
        "git_root": git.exists(),
        "agent_skill_present": matches!(skill, "modified" | "installed"),
        "skill_status": skill,
        "default_pre_commit_present": install::exists(root, Path::new(install::HOOK)).unwrap_or(false),
        "hook_status": hook,
        "lock_present": install::exists(root, Path::new("vitrifi.lock")).unwrap_or_else(|reason| {advice.push(reason); false}),
        "java": { "relevant": relevant, "java_available":java, "javac_available":javac,
            "maven_available":maven, "pom_present":pom, "wrapper_present":root.join("mvnw").is_file() || root.join("mvnw.cmd").is_file(),
            "source_root_has_java":sources, "analyzer_present":analyzer, "classpath":cp },
        "scope":"Presence checks only; no version checks, builds, downloads, hook execution or pin validation.",
        "advice": advice,
    }))
}
