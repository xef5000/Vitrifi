mod assurance;
mod ci;
mod decisions;
mod impact;
mod onboard;
mod protocols;
mod trace;
mod trust;
mod workbench;
mod workspace;

use serde_json::{json, Value};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
};
use vitrifi::{
    adapters, compiler, evidence, java, model::*, proof, review, target, targets, workflows,
};

const HELP:&str="Vitrifi — a compiled architecture language\n\nUsage: vitrifi <command> [feature.vitrifi] [--root DIR] [--json]\n\n  init       Create a feature-local source file\n  check      Compile and check a feature and its imported contracts (or all features)\n  compile    Emit the linked graph to .vitrifi/program.json (or --out FILE)\n  inspect    Read typed feature contracts in the terminal\n  source     Expand a bound implementation: source feature.vitrifi operation\n  review     Compare architecture declarations with a Git commit: --base REF\n  verify     Explicitly run declared verification commands\n  evidence   Inspect recorded evidence and detect stale inputs\n\nAll paths inside feature files are relative to that feature file.\nCompilation never executes feature source or verification commands.\n";

#[derive(Default)]
struct Args {
    command: String,
    hooks: bool,
    dry_run: bool,
    record: bool,
    feature: Option<String>,
    fail_on: Option<String>,
    port: Option<u16>,
    accept: bool,
    pinned: bool,
    strict: bool,
    allow_spec_edit: bool,
    ci: ci::Options,
    decisions: std::cell::OnceCell<Value>,
    root: PathBuf,
    entry: Option<PathBuf>,
    member: Option<String>,
    json: bool,
    out: Option<PathBuf>,
    base: Option<String>,
    java: bool,
    check_generated: bool,
    analyzer: Option<PathBuf>,
    classpath_file: Option<PathBuf>,
    source_root: Option<PathBuf>,
    runner: Vec<String>,
    timeout: Option<u64>,
    targets: Vec<PathBuf>,
}
fn arguments() -> Result<Args, String> {
    let mut args = Args {
        root: env::current_dir().map_err(|e| e.to_string())?,
        ..Args::default()
    };
    let mut it = env::args().skip(1);
    while let Some(value) = it.next() {
        match value.as_str() {
            "--" => {
                args.runner = it.collect();
                break;
            }
            "--fail-on" => {
                args.fail_on = Some(
                    it.next()
                        .ok_or("--fail-on requires widening, breaking or any")?,
                )
            }
            "--feature" => args.feature = Some(it.next().ok_or("--feature requires a name")?),
            "--dry-run" => args.dry_run = true,
            "--hooks" => args.hooks = true,
            "--port" => {
                args.port = Some(
                    it.next()
                        .ok_or("--port requires a port")?
                        .parse()
                        .map_err(|_| "Invalid --port")?,
                )
            }
            "--accept" => args.accept = true,
            "--pinned" => args.pinned = true,
            "--strict" => args.strict = true,
            "--allow-spec-edit" => args.allow_spec_edit = true,
            "--format" => args.ci.format = Some(it.next().ok_or("--format requires a value")?),
            "--baseline" => {
                args.ci.baseline = Some(it.next().ok_or("--baseline requires a file")?.into())
            }
            "--update-baseline" => args.ci.update = true,
            "--java" => args.java = true,
            "--target" => args.targets.push(
                it.next()
                    .ok_or("--target requires a .target.vitrifi path")?
                    .into(),
            ),
            "--record" => args.record = true,
            "--check" => args.check_generated = true,
            "--java-analyzer" => {
                args.analyzer = Some(
                    it.next()
                        .ok_or("--java-analyzer requires a JAR path")?
                        .into(),
                )
            }
            "--classpath-file" => {
                args.classpath_file =
                    Some(it.next().ok_or("--classpath-file requires a file")?.into())
            }
            "--source-root" => {
                args.source_root = Some(
                    it.next()
                        .ok_or("--source-root requires a directory")?
                        .into(),
                )
            }
            "--timeout" => {
                args.timeout = Some(
                    it.next()
                        .ok_or("--timeout requires seconds")?
                        .parse()
                        .map_err(|_| "Invalid --timeout")?,
                )
            }
            "--json" => args.json = true,
            "--root" => args.root = PathBuf::from(it.next().ok_or("--root requires a directory")?),
            "--out" => args.out = Some(PathBuf::from(it.next().ok_or("--out requires a file")?)),
            "--base" => args.base = Some(it.next().ok_or("--base requires a Git revision")?),
            "--help" | "-h" => {
                args.command = "help".into();
                return Ok(args);
            }
            "--version" => {
                args.command = "version".into();
                return Ok(args);
            }
            _ if value.starts_with('-') => return Err(format!("Unknown option {value}")),
            _ if args.command.is_empty() => args.command = value,
            _ if args.entry.is_none() => args.entry = Some(value.into()),
            _ if args.member.is_none() => args.member = Some(value),
            _ => return Err("Too many arguments".into()),
        }
    }
    if args.command.is_empty() {
        args.command = "help".into();
    }
    args.ci.validate(&args.command)?;
    args.json |= args.ci.enabled();
    Ok(args)
}
fn print_diagnostics(args: &Args, program: &Program) {
    for d in &program.diagnostics {
        println!(
            "{}:{}:{}: error[{}]: {}",
            d.location.path, d.location.line, d.location.column, d.code, d.message
        );
        for why in reasons(args, &d.location.path) {
            println!("  why: {why}");
        }
    }
}
fn type_name(ty: &TypeExpr) -> String {
    if ty.arguments.is_empty() {
        ty.name.clone()
    } else {
        format!(
            "{}<{}>",
            ty.name,
            ty.arguments
                .iter()
                .map(type_name)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}
fn inspect(args: &Args, program: &Program) {
    for module in &program.modules {
        println!(
            "feature {}  ({})\n  {}",
            module.name, module.path, module.purpose
        );
        for import in &module.imports {
            println!("  use {} as {}", import.path, import.alias);
        }
        for declaration in &module.declarations {
            let public = if declaration.public { "export " } else { "" };
            match &declaration.body {
                DeclBody::Operation {
                    parameters,
                    returns,
                    binding,
                    effects,
                    calls,
                    requires,
                    ensures,
                    ..
                } => {
                    println!(
                        "  {public}operation {}({}) -> {}",
                        declaration.name,
                        parameters
                            .iter()
                            .map(|p| format!("{}: {}", p.name, type_name(&p.ty)))
                            .collect::<Vec<_>>()
                            .join(", "),
                        type_name(returns)
                    );
                    println!(
                        "    binds {} {}::{}",
                        binding.language, binding.path, binding.symbol
                    );
                    println!(
                        "    effects [{}]",
                        effects
                            .iter()
                            .map(|e| format!("{} {}", e.action, e.resource.name))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    for (label, refs) in [
                        ("calls", calls),
                        ("requires", requires),
                        ("ensures", ensures),
                    ] {
                        if !refs.is_empty() {
                            println!(
                                "    {label} [{}]",
                                refs.iter()
                                    .map(|r| r.name.clone())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            );
                        }
                    }
                }
                DeclBody::Requirement { text } => println!(
                    "  {public}requirement {}: {text} [declared]",
                    declaration.name
                ),
                DeclBody::Boundary { paths, allows } => println!(
                    "  {public}boundary {} {:?} allows [{}]",
                    declaration.name,
                    paths,
                    allows
                        .iter()
                        .map(|r| r.name.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                DeclBody::Check { command, .. } => {
                    println!("  check {} {:?} [not executed]", declaration.name, command)
                }
                other => println!("  {public}{} {}", other.kind(), declaration.name),
            }
        }
        for question in &module.questions {
            println!("  question: {question}");
        }
        println!();
    }
    print_diagnostics(args, program);
}
fn reasons(args: &Args, path: &str) -> Vec<String> {
    args.decisions
        .get()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| {
            d["status"] == "accepted"
                && d["paths"]
                    .as_array()
                    .is_some_and(|paths| paths.iter().any(|p| p == path))
        })
        .map(|d| {
            format!(
                "{} — {} ({})",
                d["id"].as_str().unwrap_or_default(),
                d["decision"].as_str().unwrap_or_default(),
                d["context"].as_str().unwrap_or_default()
            )
        })
        .collect()
}

fn output(args: &Args, value: &Value) {
    let mut annotated = std::borrow::Cow::Borrowed(value);
    if args
        .decisions
        .get()
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty())
    {
        for pointer in ["/diagnostics", "/conformance/diagnostics"] {
            if !value.pointer(pointer).is_some_and(Value::is_array) {
                continue;
            }
            for diagnostic in annotated
                .to_mut()
                .pointer_mut(pointer)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(path) = diagnostic["location"]["path"].as_str() {
                    let why = reasons(args, path);
                    if !why.is_empty() {
                        diagnostic["why"] = json!(why);
                    }
                }
            }
        }
    }
    let value = annotated.as_ref();
    if args.ci.enabled() {
        args.ci.report.replace(Some(value.clone()));
        return;
    }
    println!("{}", serde_json::to_string_pretty(value).unwrap());
}

fn java_options(args: &Args) -> Result<java::Options, String> {
    let analyzer = args
        .analyzer
        .clone()
        .or_else(|| env::var_os("VITRIFI_JAVA_ANALYZER").map(PathBuf::from))
        // The Maven reactor has its own release version (see pom.xml).
        .unwrap_or(
            env::current_dir()
                .map_err(|e| e.to_string())?
                .join("integrations/java/target/vitrifi-java-0.3.0.jar"),
        );
    let java = env::var_os("VITRIFI_JAVA")
        .map(PathBuf::from)
        .or_else(|| env::var_os("JAVA_HOME").map(|p| PathBuf::from(p).join("bin/java")))
        .unwrap_or_else(|| PathBuf::from("java"));
    Ok(java::Options {
        analyzer,
        java,
        classpath_file: args
            .classpath_file
            .clone()
            .unwrap_or_else(|| "target/vitrifi-classpath.txt".into()),
        source_root: args
            .source_root
            .clone()
            .unwrap_or_else(|| "src/main/java".into()),
    })
}

fn generated_entry(root: &Path, entry: Option<&Path>) -> Result<bool, String> {
    let paths = if let Some(entry) = entry {
        vec![if entry.is_absolute() {
            entry.to_path_buf()
        } else {
            root.join(entry)
        }]
    } else {
        compiler::repository_files(root)?
            .into_iter()
            .filter(|p| p.ends_with(".vitrifi"))
            .map(|p| root.join(p))
            .collect()
    };
    Ok(paths.into_iter().any(|p| {
        fs::read_to_string(p).is_ok_and(|s| s.starts_with(vitrifi::derived::GENERATED_MARKER))
    }))
}

fn evidence_selection(args: &Args) -> java::EvidenceSelection {
    java::EvidenceSelection {
        source_root: args.source_root.clone(),
        analyzer: args
            .analyzer
            .clone()
            .or_else(|| env::var_os("VITRIFI_JAVA_ANALYZER").map(PathBuf::from)),
        classpath_file: args.classpath_file.clone(),
    }
}

fn stale_target_selection() -> Value {
    json!({"status":"stale","fresh":false,"executed":false,
        "message":"Discovered target selection changed during this command; retry to check the new targets"})
}

fn execute_proof(args: &Args, root: &Path, command: &str) -> Result<u8, String> {
    if args.check_generated || !args.runner.is_empty() || args.timeout.is_some() {
        return Err(
            "Proof commands accept neither --check, --timeout nor a runner after --".into(),
        );
    }
    let file = args.member.as_deref().ok_or("Usage: workflow prove FILE.workflow.vitrifi --base REF --out FILE.proof.json; workflow proof-check FILE.proof.json [--base REF] [--record]")?;
    let options = java_options(args)?;
    let certificate = if command == "prove" {
        let base = args
            .base
            .as_deref()
            .ok_or("workflow prove requires --base REF")?;
        let destination = args
            .out
            .as_deref()
            .ok_or("workflow prove requires --out FILE.proof.json")?;
        let certificate = proof::produce(root, Path::new(file), base, &options, &args.targets)?;
        // Replay with the checker before publishing any producer output.
        proof::check(root, &certificate, Some(base), &options, &args.targets)?;
        proof::write(root, destination, &certificate)?;
        certificate
    } else {
        if args.out.is_some() {
            return Err("workflow proof-check does not accept --out".into());
        }
        let certificate = proof::read(root, Path::new(file))?;
        proof::check(
            root,
            &certificate,
            args.base.as_deref(),
            &options,
            &args.targets,
        )?;
        certificate
    };
    if command == "prove" || args.record {
        assurance::record_proof(
            root,
            args.out.as_deref().unwrap_or_else(|| Path::new(file)),
            &certificate,
            &options,
        )?;
    }
    let mut laws = std::collections::BTreeMap::<String, usize>::new();
    for step in certificate
        .before_steps
        .iter()
        .chain(&certificate.after_steps)
    {
        let name = serde_json::to_value(step.rule)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned();
        *laws.entry(name).or_default() += 1;
    }
    output(
        args,
        &json!({"status":"passed", "claim":"workflow_equivalent", "workflow":certificate.workflow,
        "base_commit":certificate.base_commit, "base_pinned_by_caller":args.base.is_some(),
        "semantics":certificate.semantics,"rules":certificate.rules,
        "checked_steps":certificate.before_steps.len()+certificate.after_steps.len(),
        "laws":laws,"native_files_pinned":certificate.context.files.len(),"targets":certificate.context.targets,
        "common_term_sha256":certificate.common_term_sha256,
        "certificate":args.out.as_ref().map(|p|p.to_string_lossy().into_owned()).unwrap_or_else(||file.into()),
        "scope":"Algebraic workflow equivalence under unchanged native actions, policies and pinned dependencies; preserves values, rejection/failure exits and ordered action invocations. Business correctness and runtime evidence require their own review and tests."}),
    );
    Ok(0)
}

fn execute_workflows(args: &Args, root: &Path) -> Result<u8, String> {
    let subcommand = args
        .entry
        .as_ref()
        .and_then(|p| p.to_str())
        .unwrap_or("check");
    if matches!(subcommand, "prove" | "proof-check") {
        return execute_proof(args, root, subcommand);
    }
    if args.check_generated || args.out.is_some() || args.base.is_some() {
        return Err("Workflow commands do not accept --check, --out, or --base; use workflow check for validation without writes".into());
    }
    let command = args
        .entry
        .as_ref()
        .and_then(|p| p.to_str())
        .unwrap_or("check");
    if !matches!(command, "lint" | "build" | "check" | "verify") {
        return Err(
            "Usage: vitrifi workflow lint|build|check|verify [FILE.workflow.vitrifi] --root DIR"
                .into(),
        );
    }
    if command != "verify" && !args.runner.is_empty() {
        return Err("Only workflow verify accepts a command after --".into());
    }
    if command == "lint" && !args.targets.is_empty() {
        return Err("Use lint --target to lint targets, or workflow check --target to check their implementation".into());
    }
    let requested: Vec<PathBuf> = args.member.iter().map(PathBuf::from).collect();
    let set = workflows::load(root, &requested)?;
    if set.inputs.is_empty() {
        return Err("No .workflow.vitrifi files found".into());
    }
    if !set.diagnostics.is_empty() || command == "lint" {
        let passed = set.diagnostics.is_empty();
        output(
            args,
            &json!({"status":if passed {"passed"} else {"failed"}, "diagnostics":set.diagnostics, "features":set.features,
            "files":set.inputs.keys().collect::<Vec<_>>(), "scope":"Workflow syntax, types, modeled effect bounds and explicit rejection paths; Java actions not checked."}),
        );
        return Ok(if passed { 0 } else { 1 });
    }
    let options = java_options(args)?;
    if command == "build" {
        let files = set.build(root, &options, &args.targets)?;
        output(args, &json!({"status":"passed", "generated":files}));
        return Ok(0);
    }
    // Include all discovered workflow outputs when checking explicit entries as well.
    let mut all_paths = workflows::discover(root)?;
    all_paths.extend(requested);
    let mut analysis =
        java::analyze_with_workflows(root, &options, workflows::load(root, &all_paths)?)?;
    set.validate(&analysis)?;
    if !set.current(root) {
        return Err("Workflow changed during analysis; retry".into());
    }
    analysis.inputs.extend(set.inputs.clone());
    let target_set = if !args.targets.is_empty() || !targets::discover(root)?.is_empty() {
        Some(targets::load(root, &args.targets)?)
    } else {
        None
    };
    let mut context = None;
    let mut discovered_targets = Vec::new();
    if let Some(targets) = &target_set {
        let conformance = target::conform(&targets.features, &analysis.program);
        if !targets.diagnostics.is_empty() || conformance.status != "passed" {
            output(
                args,
                &json!({"status":"failed", "diagnostics":targets.diagnostics, "conformance":conformance, "executed":false}),
            );
            return Ok(1);
        }
        if !targets.current(root) {
            return Err("Targets changed during analysis; retry".into());
        }
        analysis.inputs.extend(targets.inputs.clone());
        discovered_targets = targets.files.iter().map(PathBuf::from).collect();
        context = Some(java::TargetContext {
            revision: targets.revision.clone(),
            files: targets.files.clone(),
            entries: conformance
                .operations
                .iter()
                .map(|o| java::TargetEntry {
                    feature: o.feature.clone(),
                    method: o.binding.clone(),
                    policies: o.policies.clone(),
                })
                .collect(),
        });
    }
    let mut result = json!({"status":"passed", "files":set.inputs.keys().collect::<Vec<_>>(),
        "scope":"Compiled workflow and attributed Java action bounds; runtime scenarios and native value semantics are separate obligations."});
    if command == "verify" {
        result = java::verify_with_target_selection(
            root,
            &analysis,
            &args.runner,
            args.timeout.unwrap_or(120),
            context.as_ref(),
            args.targets
                .is_empty()
                .then_some(discovered_targets.as_slice()),
        )?;
    }
    output(args, &result);
    Ok(if result["status"] == "passed" { 0 } else { 1 })
}

fn execute_targets(args: &Args, root: &Path, paths: &[PathBuf]) -> Result<u8, String> {
    if !matches!(
        args.command.as_str(),
        "lint" | "conform" | "check" | "inspect" | "compile" | "verify" | "evidence"
    ) {
        return Err(
            "--target is supported by lint, conform, check, inspect, compile, verify, and evidence"
                .into(),
        );
    }
    let unrelated_entry = args
        .entry
        .as_ref()
        .is_some_and(|path| !path.to_string_lossy().ends_with(".target.vitrifi"))
        && !generated_entry(root, args.entry.as_deref())?;
    if args.member.is_some() || unrelated_entry {
        return Err("Target commands accept .target.vitrifi entries; remove the unrelated positional file or member".into());
    }
    let set = targets::load(root, paths)?;
    let identity = json!({"revision":set.revision,"files":set.files});
    if !set.diagnostics.is_empty() || args.command == "lint" {
        let passed = set.diagnostics.is_empty();
        output(
            args,
            &json!({"status":if passed {"passed"} else {"failed"},"target":identity,
            "features":set.features,"diagnostics":set.diagnostics,"scope":"Target syntax and references only; implementation and runtime evidence are not checked by lint."}),
        );
        return Ok(if passed { 0 } else { 1 });
    }
    let native = adapters::is_native(&set.features);
    if native && args.command == "evidence" {
        output(
            args,
            &json!({"status":"unsupported","target":identity,"fresh":false,"message":"No trusted runtime evidence provider for this target. Use trace to inspect observations."}),
        );
        return Ok(1);
    }
    if args.command == "evidence" {
        let mut result = java::evidence_status_with_selection(root, &evidence_selection(args))?;
        if result["target"]["revision"] != set.revision
            || result["target"]["files"] != json!(set.files)
        {
            result["recorded_status"] = result["status"].clone();
            result["status"] = json!("stale");
            result["fresh"] = json!(false);
            result["target_gap"] = json!("Recorded evidence does not cover the selected target revision and files; run verify --target again");
        }
        let passed = result["status"] == "passed";
        output(args, &result);
        return Ok(if passed { 0 } else { 1 });
    }
    let mut analysis = match adapters::analyze(root, &set.features, &java_options(args)?) {
        Ok(analysis) => analysis,
        Err(message) => {
            output(
                args,
                &json!({"status":"failed","target":identity,"diagnostics":[{
                "code":"TARGET_ANALYSIS_FAILED","message":message}],"executed":false}),
            );
            return Ok(1);
        }
    };
    let conformance = target::conform(&set.features, &analysis.program);
    let mut result = json!({"status":conformance.status,"target":identity,"source_revision":analysis.revision,
    "conformance":conformance,"scope":[
        "Native public signatures, resource mappings, modeled effect bounds and source call-target boundaries are compared to authored targets.",
        "Runtime policies still require fresh instrumented scenarios; static conformance does not establish business correctness."
    ]});
    if native {
        result["scope"] = json!(analysis.scope);
    }
    if !set.current(root) {
        result["status"] = json!("stale");
        result["message"] = json!("Target changed during analysis; retry");
    }
    if args.command == "inspect" {
        result["analysis"] = json!(analysis);
        result["targets"] = json!(set.features);
    }
    if result["status"] == "passed" {
        if args.command == "check" {
            let generated = if native && !paths.is_empty() {
                java::check_selected_views(root, &analysis)?
            } else {
                java::generate(root, &analysis, true)?
            };
            if generated["status"] != "passed" {
                result["status"] = generated["status"].clone();
            }
            result["generated"] = generated;
        } else if args.command == "compile" {
            result["analysis"] = json!(analysis);
        } else if args.command == "verify" && native {
            result["status"] = json!("unsupported");
            result["executed"] = json!(false);
            result["message"] = json!("No trusted runtime adapter for this target. Use trace for observed scenarios, not verification.");
        } else if args.command == "verify" {
            analysis.inputs.extend(set.inputs.clone());
            let context = java::TargetContext {
                revision: set.revision.clone(),
                files: set.files.clone(),
                entries: conformance
                    .operations
                    .iter()
                    .map(|op| java::TargetEntry {
                        feature: op.feature.clone(),
                        method: op.binding.clone(),
                        policies: op.policies.clone(),
                    })
                    .collect(),
            };
            let discovered: Vec<PathBuf> = set.files.iter().map(PathBuf::from).collect();
            let automatic = args.targets.is_empty()
                && !args
                    .entry
                    .as_ref()
                    .is_some_and(|path| path.to_string_lossy().ends_with(".target.vitrifi"));
            let mut verified = java::verify_with_target_selection(
                root,
                &analysis,
                &args.runner,
                args.timeout.unwrap_or(120),
                Some(&context),
                automatic.then_some(discovered.as_slice()),
            )?;
            if set.current(root) {
                assurance::record_execution(root, &verified)?;
            }
            verified["conformance"] = json!(conformance);
            result = verified;
        }
    } else if args.command == "verify" {
        result["executed"] = json!(false);
    }
    if !set.current(root) {
        result["status"] = json!("stale");
        result["fresh"] = json!(false);
        result["message"] =
            json!("Target contents or discovered selection changed during this command; retry");
        if args.command == "verify" && result.get("workspace_revision").is_some() {
            evidence::save(root, "java-evidence.json", &result)?;
        }
    }
    if args.command == "conform" {
        assurance::record(root, &set, &analysis, &result)?;
    }
    let passed = result["status"] == "passed";
    if passed && args.command == "compile" {
        if let Some(path) = &args.out {
            let output_path = if path.is_absolute() {
                path.clone()
            } else {
                root.join(path)
            };
            fs::write(
                output_path,
                serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        } else {
            evidence::save(root, "program.json", &result)?;
        }
    }
    output(args, &result);
    Ok(if passed { 0 } else { 1 })
}

fn execute_java(args: &Args, root: &Path, expect_no_targets: bool) -> Result<u8, String> {
    if args.command == "evidence" {
        let mut result = java::evidence_status_with_selection(root, &evidence_selection(args))?;
        if expect_no_targets && !targets::discover(root)?.is_empty() {
            result = stale_target_selection();
        }
        output(args, &result);
        return Ok(if result["status"] == "passed" { 0 } else { 1 });
    }
    let options = java_options(args)?;
    if args.command == "review" {
        let mut result = java::review(
            root,
            &options,
            args.base
                .as_deref()
                .ok_or("review requires --base <Git revision>")?,
        )?;
        result["workflow_changes"] = json!(workflows::review_changes(
            root,
            args.base.as_deref().unwrap_or("HEAD")
        )?);
        result["target_changes"] = json!(targets::review_changes(
            root,
            args.base.as_deref().unwrap()
        )?);
        output(args, &result);
        return Ok(if result["status"] == "passed" { 0 } else { 1 });
    }
    let analysis =
        if args.command == "generate" && !args.java && !targets::discover(root)?.is_empty() {
            let set = targets::load(root, &[])?;
            if !set.diagnostics.is_empty()
                && !set.files.iter().all(|path| {
                    compiler::read_inside(root, path).is_ok_and(|s| {
                        target::parse_syntax(path, &s).is_ok_and(|t| t.language == "java")
                    })
                })
            {
                output(
                    args,
                    &json!({"status":"failed","diagnostics":set.diagnostics}),
                );
                return Ok(1);
            }
            if adapters::is_native(&set.features) {
                let analysis = adapters::analyze(root, &set.features, &options)?;
                if !set.current(root) {
                    return Err("Targets changed during generation; retry".into());
                }
                analysis
            } else {
                java::analyze(root, &options)?
            }
        } else {
            java::analyze(root, &options)?
        };
    if expect_no_targets && !targets::discover(root)?.is_empty() {
        output(args, &stale_target_selection());
        return Ok(1);
    }
    let mut result=match args.command.as_str() {
        "generate" => java::generate(root,&analysis,args.check_generated)?,
        "check" => java::generate(root,&analysis,true)?,
        "inspect" | "compile" => {
            let value=json!({"status":java::static_status(&analysis),"analysis":analysis});
            value
        },
        "verify" => java::verify_with_target_selection(root,&analysis,&args.runner,args.timeout.unwrap_or(120),None,expect_no_targets.then_some(&[]))?,
        _ => return Err(format!("{} is not supported by the generated Java workflow; use generate, check, inspect, compile, review, verify, or evidence with --java",args.command)),
    };
    if expect_no_targets && !targets::discover(root)?.is_empty() {
        result["status"] = json!("stale");
        result["fresh"] = json!(false);
        result["message"] = stale_target_selection()["message"].clone();
        if args.command == "verify" && result.get("workspace_revision").is_some() {
            evidence::save(root, "java-evidence.json", &result)?;
        }
    }
    if args.command == "generate" && !args.check_generated && result["status"] == "passed" {
        assurance::record_views(root, &analysis)?;
    }
    if args.command == "generate" && !targets::discover(root)?.is_empty() {
        result["target_conformance"] = json!("not_checked");
        result["target_hint"] = json!("Generation updates implementation facts. Run conform or check with explicit --target paths to check architecture targets.");
    }
    let passed = result["status"] == "passed";
    if passed && args.command == "compile" {
        if let Some(path) = &args.out {
            let target = if path.is_absolute() {
                path.clone()
            } else {
                root.join(path)
            };
            fs::write(
                target,
                serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        } else {
            evidence::save(root, "program.json", &result)?;
        }
    }
    output(args, &result);
    Ok(if passed { 0 } else { 1 })
}

fn execute(args: &Args) -> Result<u8, String> {
    if args.record
        && !(args.command == "workflow" && args.entry.as_deref() == Some(Path::new("proof-check")))
    {
        return Err("--record requires workflow proof-check".into());
    }
    if args.command == "help" {
        print!("{HELP}");
        println!("{TOOLS}");
        println!("\nGenerated Java/Spring workflow (JDK 21+):\n  generate   Derive feature-local .vitrifi files from annotated Java source\n  generate --check  Check generated snapshots without writing\n  check/inspect/review/verify --java  Analyze implementation-derived facts\n\n  --java-analyzer JAR   Or VITRIFI_JAVA_ANALYZER\n  --classpath-file FILE   Defaults to target/vitrifi-classpath.txt inside --root\n  --source-root DIR       Defaults to src/main/java inside --root\n  verify --java -- COMMAND...  Explicit instrumented test command\n  --timeout SECONDS       Verification limit; defaults to 120\n\nGenerated .vitrifi snapshots automatically select Java analysis.\n");
        println!("Executable workflow pilot:\n  workflow lint|build|check|verify [FILE.workflow.vitrifi] --root DIR\n  build validates Java actions before emitting Spring services.\n  verify accepts -- COMMAND... for instrumented scenarios.\n  workflow prove FILE --base REF --out FILE.proof.json\n  workflow proof-check FILE.proof.json [--base REF] [--record]\n");
        println!("Authored architecture targets:\n  lint --target FILE      Check a .target.vitrifi without Java or implementation\n  conform --target FILE   Compare authored constraints to source facts\n  verify --target FILE -- COMMAND...  Check conformance and target-linked evidence\n  --target FILE           Repeat to check several feature-local targets\n\ncheck, inspect, compile, verify and evidence discover .target.vitrifi files by default.\nUse explicit --target paths in CI so deleting a target cannot remove its obligations.\n");
        return Ok(0);
    }
    if args.command == "version" {
        println!("vitrifi {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    let root = args.root.canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() {
        return Err("--root must name a directory".into());
    }
    if let Some(code) = tools(args, &root)? {
        return Ok(code);
    }
    if args.command == "workflow" {
        return execute_workflows(args, &root);
    }
    let mut target_paths = args.targets.clone();
    if let Some(entry) = &args.entry {
        if entry.to_string_lossy().ends_with(".target.vitrifi") {
            target_paths.push(entry.clone());
        }
    }
    // Resolve only the user's root spelling, not target files or descendants.
    // This accepts root aliases (such as macOS /var) while read_inside still
    // rejects symlinks and traversal within the selected root.
    let supplied_root = if args.root.is_absolute() {
        args.root.clone()
    } else {
        env::current_dir()
            .map_err(|e| e.to_string())?
            .join(&args.root)
    };
    for path in &mut target_paths {
        if path.is_absolute() {
            if let Ok(relative) = path.strip_prefix(&supplied_root) {
                *path = relative.to_path_buf();
            }
        }
    }
    if !target_paths.is_empty() || matches!(args.command.as_str(), "lint" | "conform") {
        return execute_targets(args, &root, &target_paths);
    }
    let generated = matches!(
        args.command.as_str(),
        "check" | "inspect" | "compile" | "review" | "verify" | "source" | "evidence"
    ) && generated_entry(&root, args.entry.as_deref())?;
    let explicit_legacy = args.entry.is_some() && !args.java && !generated;
    let discover_targets = !explicit_legacy
        && matches!(
            args.command.as_str(),
            "check" | "inspect" | "compile" | "verify" | "evidence"
        );
    if discover_targets {
        let discovered = targets::discover(&root)?;
        if !discovered.is_empty() {
            return execute_targets(args, &root, &[]);
        }
    }
    if args.java
        || args.command == "generate"
        || generated
        || (!explicit_legacy
            && matches!(
                args.command.as_str(),
                "check" | "inspect" | "compile" | "verify" | "source" | "evidence" | "review"
            )
            && !workflows::discover(&root)?.is_empty())
    {
        return execute_java(args, &root, discover_targets);
    }
    if args.command == "init" {
        let entry = args
            .entry
            .as_deref()
            .unwrap_or(Path::new("feature.vitrifi"));
        if entry.extension().and_then(|e| e.to_str()) != Some("vitrifi") {
            return Err("Feature source must have a .vitrifi extension".into());
        }
        let target = if entry.is_absolute() {
            entry.to_path_buf()
        } else {
            root.join(entry)
        };
        let parent = target
            .parent()
            .unwrap()
            .canonicalize()
            .map_err(|_| "Create the feature directory first")?;
        if !parent.starts_with(&root) {
            return Err("Feature must be inside --root".into());
        }
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| format!("Cannot create {}: {e}", target.display()))?;
        file.write_all(b"// Keep this file beside the feature implementation.\nfeature Example {\n  purpose \"Describe this capability.\";\n\n  requirement Behavior \"Describe a behavior the implementation must preserve.\";\n\n  // Import other feature contracts with: use \"../other/feature.vitrifi\" as Other;\n  // (use declarations go before the feature block.)\n}\n").map_err(|e|e.to_string())?;
        output(
            args,
            &json!({"created":target,"next":"Add typed operations, bindings and relationships in this feature file."}),
        );
        return Ok(0);
    }
    if args.command == "evidence" {
        let mut value = evidence::status(&root)?;
        if value["fresh"] == true {
            let program = compiler::compile(&root, args.entry.as_deref())?;
            if !program.diagnostics.is_empty() || value["compilation_revision"] != program.revision
            {
                value = json!({"status":"stale", "fresh":false, "recorded_status":value["status"],
                    "message":"Evidence does not cover this feature selection. Verify the same selection first."});
            }
        }
        let code = if value["status"] == "passed" { 0 } else { 1 };
        output(args, &value);
        return Ok(code);
    }
    if args.command == "review" {
        let mut result = review::review(
            &root,
            args.base
                .as_deref()
                .ok_or("review requires --base <Git revision>")?,
            args.entry.as_deref(),
        )?;
        result["workflow_changes"] = json!(workflows::review_changes(
            &root,
            args.base.as_deref().unwrap_or("HEAD")
        )?);
        result["target_changes"] = json!(targets::review_changes(
            &root,
            args.base.as_deref().unwrap()
        )?);
        output(args, &result);
        return Ok(0);
    }
    if !["check", "compile", "inspect", "source", "verify"].contains(&args.command.as_str()) {
        return Err(format!("Unknown command {}\n{HELP}", args.command));
    }
    let program = compiler::compile(&root, args.entry.as_deref())?;
    let passed = program.diagnostics.is_empty();
    match args.command.as_str() {
        "check" => {
            if args.json {
                output(
                    args,
                    &json!({"status":if passed{"passed"}else{"failed"},"revision":program.revision,"features":program.modules.len(),"source_files":program.host_files.len(),"diagnostics":program.diagnostics,"limitations":program.limitations}),
                );
            } else {
                print_diagnostics(args, &program);
                println!(
                    "{}: {} feature modules, {} source files, {} relationships",
                    if passed { "PASS" } else { "FAIL" },
                    program.modules.len(),
                    program.host_files.len(),
                    program.edges.len()
                );
                for limitation in &program.limitations {
                    println!("  {limitation}");
                }
            }
        }
        "inspect" => {
            if args.json {
                output(args, &json!(program));
            } else {
                inspect(args, &program);
            }
        }
        "compile" => {
            if !passed {
                if args.json {
                    output(args, &json!(program));
                } else {
                    print_diagnostics(args, &program);
                }
                return Ok(1);
            }
            let value = json!(program);
            let path = if let Some(path) = &args.out {
                let target = if path.is_absolute() {
                    path.clone()
                } else {
                    root.join(path)
                };
                fs::write(&target, serde_json::to_vec_pretty(&value).unwrap())
                    .map_err(|e| e.to_string())?;
                target
            } else {
                evidence::save(&root, "program.json", &value)?;
                root.join(".vitrifi/program.json")
            };
            output(
                args,
                &json!({"compiled":path,"revision":program.revision,"features":program.modules.len()}),
            );
        }
        "source" => {
            if !passed {
                if args.json {
                    output(
                        args,
                        &json!({"status":"compile_failed","diagnostics":program.diagnostics}),
                    );
                } else {
                    print_diagnostics(args, &program);
                }
                return Ok(1);
            }
            let member = args
                .member
                .as_deref()
                .ok_or("source requires a feature entry and an operation name")?;
            let mut found = vec![];
            for module in &program.modules {
                for d in &module.declarations {
                    if d.name == member || format!("{}::{}", module.name, d.name) == member {
                        if let DeclBody::Operation { binding, .. } = &d.body {
                            found.push((module, binding));
                        }
                    }
                }
            }
            if found.len() != 1 {
                return Err(format!(
                    "Expected one operation {member}, found {}",
                    found.len()
                ));
            }
            let (module, binding) = found[0];
            let path = compiler::relative_path(&module.path, &binding.path)?;
            let file = program.host_files.iter().find(|f| f.path == path).unwrap();
            let symbol = file
                .symbols
                .iter()
                .find(|s| s.name == binding.symbol)
                .unwrap();
            let raw = compiler::read_inside(&root, &path)?;
            if program.inputs.get(&path) != Some(&compiler::hash_bytes(raw.as_bytes())) {
                return Err("Source changed after compilation; retry source expansion".into());
            }
            let source = raw
                .lines()
                .skip(symbol.line - 1)
                .take(symbol.end_line - symbol.line + 1)
                .collect::<Vec<_>>()
                .join("\n");
            if args.json {
                output(
                    args,
                    &json!({"path":path,"line":symbol.line,"source":source,"revision":program.revision}),
                );
            } else {
                println!("{path}:{}\n\n{source}", symbol.line);
            }
        }
        "verify" => {
            if !passed {
                if args.json {
                    output(
                        args,
                        &json!({"status":"compile_failed","diagnostics":program.diagnostics}),
                    );
                } else {
                    print_diagnostics(args, &program);
                }
                return Ok(1);
            }
            let value = evidence::verify(&root, &program)?;
            let code = if value["status"] == "passed" { 0 } else { 1 };
            output(args, &value);
            return Ok(code);
        }
        _ => unreachable!(),
    }
    Ok(if passed { 0 } else { 1 })
}
fn run(args: &Args) -> Result<u8, String> {
    let result = execute(args);
    if !args.ci.enabled() {
        return result;
    }
    let (code, value) = match result {
        Ok(code) => (code, args.ci.report.take().ok_or("Missing command report")?),
        Err(error) => (2, json!({"status":"error","error":error})),
    };
    args.ci.finish(&args.root, &args.command, code, value)
}

fn main() -> ExitCode {
    match arguments() {
        Ok(args) => match run(&args) {
            Ok(code) => ExitCode::from(code),
            Err(error) => {
                if args.json {
                    println!("{}", json!({"error":error}));
                } else {
                    eprintln!("vitrifi: {error}");
                }
                ExitCode::from(2)
            }
        },
        Err(error) => {
            eprintln!("vitrifi: {error}");
            ExitCode::from(2)
        }
    }
}

const TOOLS: &str = r#"Working with an existing repository:
  scan | languages | doctor     Inspect implementation coverage and prerequisites
  draft [PATH] | setup [--hooks]  Start with reviewed ownership and agent guidance
  skill list|show|install|uninstall [--dry-run]  Manage agent instructions
  hook list|install|uninstall [--dry-run]      Manage local checks
  impact FILE                   Trace declared callers, checks and effect sites
  map | contract FILE | vet     Inspect architecture before editing
  decisions [ID] | why FILE | assurance    Review intent and evidence limits
  diff --base REF [--fail-on widening|breaking|any]  Review spec changes
  history [FILE]              Inspect committed architecture changes
  pin [--check | --accept]      Compare or explicitly accept the spec lock
  check --strict --base REF     Reject unapproved changes (exit 3)
  check --pinned                Require the lock even when absent
  --allow-spec-edit             Skip the spec gate for one authorized invocation
  --format json|text|sarif|github|markdown|junit
  --baseline FILE [--update-baseline]  Track existing static findings
  report [--out FILE] | serve [--port PORT]  Browse a local architecture report
  --base REF --feature NAME   Include review changes or focus a feature
  trace FILE --target FILE      Evaluate recorded observations, not proof
  mcp | lsp                     Read-only tools over stdio
  doc [TOPIC]                   Read the bundled reference offline
"#;

fn tools(args: &Args, root: &Path) -> Result<Option<u8>, String> {
    let cmd = args.command.as_str();
    let entry = args.entry.as_deref();
    let base = args.base.as_deref();
    let gated = matches!(cmd, "lint" | "check" | "conform" | "verify")
        || (cmd == "workflow"
            && matches!(
                entry.and_then(Path::to_str),
                Some("lint" | "check" | "verify" | "build")
            ));
    if (args.strict || args.pinned || args.allow_spec_edit) && !gated {
        return Err("Spec gate options require lint, check, conform or verify".into());
    }
    if args.strict && base.is_none() {
        return Err("--strict requires --base REF".into());
    }
    if args.accept && (cmd != "pin" || args.check_generated || base.is_some()) {
        return Err("Use pin --accept without --check or --base".into());
    }
    if args.dry_run && !matches!(cmd, "skill" | "hook") {
        return Err("--dry-run requires skill or hook".into());
    }
    if args.fail_on.is_some() && cmd != "diff" {
        return Err("--fail-on requires diff".into());
    }
    if args.feature.is_some() && !matches!(cmd, "serve" | "report") {
        return Err("--feature requires serve or report".into());
    }
    if args.hooks && cmd != "setup" || args.port.is_some() && cmd != "serve" {
        return Err("--hooks requires setup; --port requires serve".into());
    }
    if gated {
        let locked = root
            .join("vitrifi.lock")
            .try_exists()
            .map_err(|e| e.to_string())?;
        if !args.allow_spec_edit
            && (locked || root.join("vitrifi.lock").is_symlink() || args.pinned || args.strict)
        {
            let explicit = if cmd == "workflow" {
                args.member.as_deref().map(Path::new)
            } else {
                entry
            };
            if explicit.is_some() || !args.targets.is_empty() {
                let files = compiler::repository_files(root)?;
                for path in explicit
                    .into_iter()
                    .chain(args.targets.iter().map(PathBuf::as_path))
                {
                    let full = root.join(path);
                    let relative = full
                        .canonicalize()
                        .ok()
                        .and_then(|p| p.strip_prefix(root).ok().map(compiler::slash));
                    if !relative.is_some_and(|p| files.binary_search(&p).is_ok()) {
                        output(
                            args,
                            &json!({"status":"drift","executed":false,"diagnostics":[{"code":"SPEC_EDIT_UNACCEPTED","location":compiler::location(&compiler::slash(path)),"message":"Explicit selection is outside the pinned inventory"}]}),
                        );
                        return Ok(Some(3));
                    }
                }
            }
            if let Some(report) = trust::gate(
                root,
                if args.strict || args.pinned {
                    base
                } else {
                    None
                },
            )? {
                output(args, &report);
                return Ok(Some(3));
            }
        }
        match decisions::list(root) {
            Ok(records) => {
                let _ = args.decisions.set(records);
            }
            Err(error) => {
                output(
                    args,
                    &json!({"status":"failed","diagnostics":[{"code":"INVALID_DECISION","message":error}]}),
                );
                return Ok(Some(1));
            }
        }
    }
    if !matches!(
        cmd,
        "skill"
            | "hook"
            | "why"
            | "impact"
            | "scan"
            | "languages"
            | "doctor"
            | "draft"
            | "setup"
            | "map"
            | "contract"
            | "vet"
            | "assurance"
            | "decisions"
            | "pin"
            | "diff"
            | "history"
            | "report"
            | "serve"
            | "mcp"
            | "lsp"
            | "trace"
            | "doc"
    ) {
        return Ok(None);
    }
    if args.member.is_some()
        || !args.runner.is_empty()
        || (!args.targets.is_empty() && cmd != "trace")
        || (entry.is_some()
            && !matches!(
                cmd,
                "impact"
                    | "why"
                    | "skill"
                    | "hook"
                    | "contract"
                    | "decisions"
                    | "draft"
                    | "history"
                    | "trace"
                    | "doc"
                    | "scan"
            ))
    {
        return Err(format!("Unexpected arguments for {cmd}"));
    }
    let code = match cmd {
        "impact" => impact::run(root, entry, args.json)?,
        "hook" => onboard::hook(root, entry, args.dry_run, args.json)?,
        "skill" => onboard::skill(root, entry, args.dry_run, args.json)?,
        "scan" | "languages" | "doctor" | "draft" | "setup" => {
            onboard::run(cmd, root, entry, args.hooks, args.json)?
        }
        "map" | "contract" | "vet" | "assurance" => workspace::run(cmd, root, entry, args.json)?,
        "decisions" | "why" => decisions::run(root, entry, args.json)?,
        "pin" | "diff" | "history" => trust::run(
            if args.accept { "pin-accept" } else { cmd },
            root,
            entry,
            base,
            args.json,
            args.fail_on.as_deref(),
        )?,
        "report" | "serve" => workbench::run(
            cmd,
            root,
            args.out.as_deref(),
            args.port.unwrap_or(7878),
            base,
            args.feature.as_deref(),
        )?,
        "mcp" | "lsp" => protocols::run(cmd, root)?,
        "trace" => trace::run(root, entry, &args.targets, args.json)?,
        "doc" => reference(entry, args.json)?,
        _ => unreachable!(),
    };
    Ok(Some(code))
}

fn topics() -> &'static [(&'static str, &'static str)] {
    macro_rules! topics { ($($topic:literal),*) => { [$(($topic, include_str!(concat!("../docs/",$topic,".md")))),*] }; }
    &topics!(
        "architecture",
        "assurance",
        "language",
        "reading-vitrifi",
        "targets",
        "java-spring",
        "workflows",
        "proof-certificates",
        "map-and-contract",
        "native-languages",
        "python",
        "typescript",
        "rust",
        "go",
        "cpp",
        "managed",
        "sql",
        "decisions",
        "effects",
        "trace",
        "trust",
        "workbench",
        "protocols",
        "mcp",
        "lsp",
        "onboarding",
        "impact",
        "ci",
        "polyglot"
    )
}
fn reference(entry: Option<&Path>, json: bool) -> Result<u8, String> {
    let pages = topics();
    if let Some(entry) = entry {
        let (topic, body) = pages
            .iter()
            .find(|(name, _)| Path::new(name) == entry)
            .ok_or("Unknown topic; run vitrifi doc to list topics")?;
        if json {
            println!("{}", json!({"topic":topic,"body":body}));
        } else {
            print!("{body}");
        }
    } else {
        let names: Vec<_> = pages.iter().map(|(name, _)| name).collect();
        if json {
            println!("{}", json!({"topics":names}));
        } else {
            for name in names {
                println!("{name}");
            }
        }
    }
    Ok(0)
}
