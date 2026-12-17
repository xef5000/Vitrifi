//! Render the same command result for local and CI consumers. A baseline is a
//! multiset: a second occurrence of an existing finding is still new debt.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Options {
    pub format: Option<String>,
    pub baseline: Option<PathBuf>,
    pub update: bool,
    pub report: RefCell<Option<Value>>,
}

impl Options {
    pub fn enabled(&self) -> bool {
        self.format.is_some() || self.baseline.is_some() || self.update
    }
    pub fn validate(&self, cmd: &str) -> Result<(), String> {
        if !self.enabled() {
            return Ok(());
        }
        if !matches!(
            cmd,
            "lint" | "check" | "verify" | "conform" | "generate" | "evidence" | "review"
        ) {
            return Err(
                "CI output requires lint, check, conform, verify, generate, review or evidence"
                    .into(),
            );
        }
        if (self.update || self.baseline.is_some()) && !matches!(cmd, "lint" | "check" | "conform")
        {
            return Err("Baselines apply only to static lint, check and conform results".into());
        }
        if !matches!(
            self.format.as_deref(),
            None | Some("text" | "json" | "sarif" | "github" | "markdown" | "junit")
        ) {
            return Err("Unknown output format".into());
        }
        Ok(())
    }
    pub fn finish(
        &self,
        root: &Path,
        cmd: &str,
        mut code: u8,
        mut report: Value,
    ) -> Result<u8, String> {
        let mut findings = Vec::new();
        for pointer in [
            "/diagnostics",
            "/conformance/diagnostics",
            "/target/diagnostics",
            "/generated/diagnostics",
        ] {
            if let Some(ds) = report.pointer(pointer).and_then(Value::as_array) {
                findings.extend(ds.iter().map(Finding::new));
            }
        }
        if code != 0 && findings.is_empty() {
            let message = report["error"]
                .as_str()
                .or(report["message"].as_str())
                .or(report["status"].as_str())
                .unwrap_or("Command failed");
            findings.push(Finding::new(
                &json!({"code":"VITRIFI_FAILURE","message":message}),
            ));
        }
        // Never turn an unperformed check, a stale view, or a trust failure green.
        if (self.update || self.baseline.is_some())
            && code <= 1
            && (code == 0
                || (report["status"] == "failed"
                    && report.get("generated").is_none()
                    && (report.get("target").is_none()
                        || cmd == "lint"
                        || (cmd == "conform" && report.get("conformance").is_some()))
                    && findings.iter().all(Finding::eligible)))
        {
            let path = root.join(
                self.baseline
                    .as_deref()
                    .unwrap_or(Path::new("vitrifi.baseline.json")),
            );
            let mut prior = if path.try_exists().map_err(|e| e.to_string())? {
                Baseline::load(&path, cmd)?
            } else if self.update {
                Baseline::new(cmd)
            } else {
                return Err(format!("Missing baseline {}", path.display()));
            };
            let mut current = Baseline::new(cmd);
            let total = findings.len();
            findings.retain(|f| {
                let key = f.key();
                *current.counts.entry(key.clone()).or_default() += 1;
                if let Some(n) = prior.counts.get_mut(&key).filter(|n| **n > 0) {
                    *n -= 1;
                    false
                } else {
                    true
                }
            });
            let fixed = prior
                .counts
                .values()
                .copied()
                .fold(0usize, usize::saturating_add);
            if self.update {
                current.save(&path)?;
            }
            report["baseline"] = json!({"existing":total-findings.len(),"new":findings.len(),"fixed":fixed,"updated":self.update});
            if code == 1 && findings.is_empty() {
                code = 0;
                report["status"] = json!("baselined");
            }
        }
        let status =
            report["status"]
                .as_str()
                .unwrap_or(if code == 0 { "passed" } else { "failed" });
        match self.format.as_deref().unwrap_or("json") {
            "json" => println!("{}", serde_json::to_string_pretty(&report).unwrap()),
            "sarif" => println!("{}", sarif(&findings, code)),
            "github" => {
                for f in &findings {
                    println!(
                        "::{} file={},line={},col={},title={}::{}",
                        if code == 0 { "warning" } else { "error" },
                        gh(&f.path, true),
                        f.line,
                        f.column,
                        gh(&f.code, true),
                        gh(&f.message, false)
                    );
                }
            }
            "junit" => {
                println!("<testsuite name=\"vitrifi\" tests=\"1\" failures=\"{}\"><testcase name=\"{cmd}\">",u8::from(code!=0));
                if code != 0 {
                    println!("<failure message=\"{}\">", xml(status));
                    for f in findings {
                        println!("{}", xml(&f.text()));
                    }
                    println!("</failure>");
                }
                println!("</testcase></testsuite>");
            }
            format => {
                let markdown = format == "markdown";
                println!(
                    "{}Vitrifi {cmd}: {status} ({} findings)",
                    if markdown { "## " } else { "" },
                    findings.len()
                );
                if let Some(b) = report.get("baseline") {
                    println!("Baseline: {b}")
                }
                for f in findings {
                    if markdown {
                        println!("- {}", xml(&f.text()).replace('\n', " "))
                    } else {
                        println!("{}", f.text())
                    }
                }
            }
        }
        Ok(code)
    }
}

#[derive(Deserialize, Serialize)]
struct Baseline {
    schema: String,
    command: String,
    counts: BTreeMap<String, usize>,
}
impl Baseline {
    fn new(cmd: &str) -> Self {
        Self {
            schema: "vitrifi.baseline/1".into(),
            command: cmd.into(),
            counts: BTreeMap::new(),
        }
    }
    fn load(path: &Path, cmd: &str) -> Result<Self, String> {
        let file = fs::File::open(path).map_err(|e| e.to_string())?;
        let value: Self =
            serde_json::from_reader(file).map_err(|e| format!("Invalid baseline: {e}"))?;
        if value.schema != "vitrifi.baseline/1" || value.command != cmd {
            return Err("Baseline schema or command mismatch".into());
        }
        Ok(value)
    }
    fn save(&self, path: &Path) -> Result<(), String> {
        let mut tmp =
            tempfile::NamedTempFile::new_in(path.parent().ok_or("Invalid baseline path")?)
                .map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut tmp, self).map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
struct Finding {
    code: String,
    message: String,
    path: String,
    line: u64,
    column: u64,
}
impl Finding {
    fn new(d: &Value) -> Self {
        let loc = d.get("location").unwrap_or(d);
        Self {
            code: d["code"].as_str().unwrap_or("VITRIFI_FAILURE").into(),
            message: d["message"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| d.to_string()),
            path: loc["path"].as_str().unwrap_or("").into(),
            line: loc["line"].as_u64().unwrap_or(1).max(1),
            column: loc["column"].as_u64().unwrap_or(1).max(1),
        }
    }
    fn eligible(&self) -> bool {
        !self.path.is_empty()
            && matches!(
                self.code.as_str(),
                "BOUNDARY_VIOLATION"
                    | "UNCLASSIFIED_DEPENDENCY"
                    | "UNDECLARED_EFFECT"
                    | "UNKNOWN_NAME"
                    | "TARGET_EFFECT_EXCEEDED"
                    | "TARGET_DEPENDENCY_EXCEEDED"
                    | "TARGET_UNDECLARED_ENTRY"
                    | "TARGET_SIGNATURE"
                    | "TARGET_BOUNDARY_COVERAGE"
                    | "TARGET_MISSING_ENTRY"
            )
    }
    fn key(&self) -> String {
        format!(
            "{:x}",
            Sha256::digest(format!(
                "{}\0{}\0{}",
                self.code,
                self.path,
                self.message
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            ))
        )
    }
    fn text(&self) -> String {
        format!(
            "{}:{}:{} [{}] {}",
            self.path, self.line, self.column, self.code, self.message
        )
    }
}
fn xml(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r'))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn gh(s: &str, property: bool) -> String {
    let s = s
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A");
    if property {
        s.replace(':', "%3A").replace(',', "%2C")
    } else {
        s
    }
}
fn uri(path: &str) -> String {
    path.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
fn sarif(findings: &[Finding], code: u8) -> Value {
    let rules: Vec<_> = findings
        .iter()
        .map(|f| &f.code)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|id| json!({"id":id,"shortDescription":{"text":id}}))
        .collect();
    let results:Vec<_>=findings.iter().map(|f|{
        let mut value=json!({"ruleId":f.code,"message":{"text":f.message},"level":if code==0{"warning"}else{"error"},"partialFingerprints":{"vitrifi/v1":f.key()}});
        if !f.path.is_empty(){value["locations"]=json!([{"physicalLocation":{"artifactLocation":{"uri":uri(&f.path)},"region":{"startLine":f.line,"startColumn":f.column}}}])}
        value
    }).collect();
    json!({"version":"2.1.0","$schema":"https://json.schemastore.org/sarif-2.1.0.json","runs":[{"tool":{"driver":{"name":"Vitrifi","version":env!("CARGO_PKG_VERSION"),"rules":rules}},"invocations":[{"executionSuccessful":code!=2}],"results":results}]})
}
