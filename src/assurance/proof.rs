use super::*;
use vitrifi::{proof as certificate, proof_context, proof_kernel, workflow};
const SCHEMA: &str = "vitrifi.proof-check/1";
fn receipt(workflow: &str) -> String {
    format!(
        ".vitrifi/proof-check-{}.json",
        compiler::hash_bytes(workflow.as_bytes())
    )
}

pub(crate) fn record_proof(
    root: &Path,
    path: &Path,
    cert: &certificate::Certificate,
    options: &java::Options,
) -> Result<(), String> {
    let path = proof_context::relative(root, path)?;
    let source = compiler::read_inside(root, &path)?;
    if read(root, &path) != Some(json!(cert)) {
        return Err("Proof changed after checking".into());
    }
    let classpath = compiler::hash_bytes(
        &fs::read(root.join(&options.classpath_file)).map_err(|e| e.to_string())?,
    );
    save(
        root,
        &receipt(&cert.workflow),
        json!({"schema":SCHEMA,"path":path,"sha256":compiler::hash_bytes(source.as_bytes()),"workflow":cert.workflow,"base":cert.base_commit,"analyzer":options.analyzer,"classpath":options.classpath_file,"classpath_sha256":classpath,"context_sha256":digest(&json!(cert.context))}),
    )
}

// The receipt is not a proof. Independently fetch both real endpoints as data,
// validate the immutable baseline and replay every law in the abstract kernel.
fn replay(root: &Path, cert: &certificate::Certificate, data: &Value) -> bool {
    if cert.schema != certificate::SCHEMA
        || cert.semantics != workflow::SEMANTICS
        || cert.rules != proof_kernel::RULES
        || cert.implementation_sha256 != certificate::implementation()
        || !matches!(cert.base_commit.len(), 40 | 64)
        || !cert.base_commit.bytes().all(|b| b.is_ascii_hexdigit())
        || data["base"] != cert.base_commit
        || data["context_sha256"] != digest(&json!(cert.context))
    {
        return false;
    }
    let env = &cert.context.environment;
    let cp = Path::new(text(&data["classpath"]));
    if file_hash(root, Path::new(text(&data["analyzer"]))).as_ref() != Some(&env.analyzer_sha256)
        || file_hash(root, cp).as_deref() != data["classpath_sha256"].as_str()
        || !data["classpath_sha256"].is_string()
    {
        return false;
    }
    let Ok(raw) = fs::read_to_string(root.join(cp)) else {
        return false;
    };
    let paths: Vec<_> = std::env::split_paths(raw.trim())
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    if paths.len() != env.classpath.len()
        || paths
            .iter()
            .zip(&env.classpath)
            .any(|(path, d)| d.kind != "file" || file_hash(root, path).as_ref() != Some(&d.sha256))
    {
        return false;
    }
    let Ok(pair) = proof_context::load_pair(root, Path::new(&cert.workflow), &cert.base_commit)
    else {
        return false;
    };
    pair.commit == cert.base_commit
        && compiler::hash_bytes(pair.before_source.as_bytes()) == cert.before_sha256
        && compiler::hash_bytes(pair.after_source.as_bytes()) == cert.after_sha256
        && proof_context::inventory_current(root, &pair, &cert.context)
        && proof_kernel::check(
            &pair.before,
            &pair.after,
            &cert.before_steps,
            &cert.after_steps,
            &cert.common_term_sha256,
        )
        .is_ok()
}

pub(super) fn equivalence(
    root: &Path,
    files: &[String],
    revision: Option<&str>,
    feature: &Value,
) -> Value {
    let path = text(&feature["path"]);
    let mut row = claim(feature, "", "workflow_equivalence");
    row["limits"]=json!(["Only abstract workflow equivalence to the named baseline. No JVM, native leaf or business correctness proof."]);
    row["next"] = json!(format!(
        "vitrifi workflow prove {path} --base HEAD --out change.proof.json"
    ));
    let record_path = receipt(path);
    let data = read(root, &record_path).unwrap_or_default();
    for file in files.iter().filter(|f| f.ends_with(".proof.json")) {
        let Some(value) = read(root, file).filter(|v| v["workflow"] == path) else {
            continue;
        };
        let checked = current(&data, SCHEMA, revision)
            && data["workflow"] == path
            && data["path"] == *file
            && file_hash(root, Path::new(file)).as_deref() == data["sha256"].as_str()
            && serde_json::from_value(value).is_ok_and(|cert| replay(root, &cert, &data));
        add(
            &mut row,
            "evidence",
            artifact(
                root,
                file,
                checked,
                if checked {
                    "kernel replay passed"
                } else {
                    "certificate present, unchecked or stale"
                },
            ),
        );
        if checked {
            promote(
                &mut row,
                "proved",
                "recorded workflow check + independent kernel replay",
            );
            add(
                &mut row,
                "evidence",
                artifact(root, &record_path, true, "scoped proof-check receipt"),
            );
            row["base_commit"] = data["base"].clone();
            row["next"] = json!("");
            break;
        }
        row["provenance"] = json!("certificate present, unchecked or stale");
        row["next"] = json!(format!("vitrifi workflow proof-check {file} --record"));
    }
    row
}
