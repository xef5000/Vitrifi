use serde_json::Value;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("?")
}
fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

pub(super) fn print(command: &str, v: &Value) {
    println!("Vitrifi {command}: {}", text(&v["status"]));
    if let Some(path) = v["entry"].as_str() {
        println!("File: {path}");
    }
    if matches!(command, "map" | "contract") {
        for feature in rows(&v["features"]) {
            println!(
                "\n{} {} ({})\n  {}",
                text(&feature["kind"]),
                text(&feature["name"]),
                text(&feature["path"]),
                text(&feature["purpose"])
            );
            for key in [
                "operations",
                "resources",
                "boundaries",
                "requirements",
                "checks",
                "leaves",
            ] {
                let names: Vec<_> = rows(&feature[key])
                    .map(|item| text(&item["name"]))
                    .collect();
                if !names.is_empty() {
                    println!("  {key}: {}", names.join(", "));
                }
            }
        }
        for o in rows(&v["ownership"]) {
            println!(
                "{} -> {} ({})",
                text(&o["path"]),
                text(&o["feature"]),
                text(&o["via"])
            );
        }
        for edge in rows(&v["edges"]).filter(|e| e["relation"] != "owns") {
            println!(
                "  {} {} {}",
                text(&edge["from"]),
                text(&edge["relation"]),
                text(&edge["to"])
            );
        }
        for decision in rows(&v["decisions"]) {
            println!(
                "Decision {}: {} ({})",
                text(&decision["id"]),
                text(&decision["title"]),
                text(&decision["status"])
            );
            if command == "contract" && decision["status"] == "accepted" {
                println!("  why: {}", text(&decision["context"]));
            }
        }
    }
    for a in rows(&v["assurance"]) {
        println!(
            "{}: static {}, runtime {}, policy {}, proof {}",
            text(&a["path"]),
            text(&a["static_status"]),
            text(&a["runtime_status"]),
            text(&a["policy_status"]),
            text(&a["proof_status"])
        );
    }
    if matches!(command, "assurance" | "contract" | "map") {
        for row in rows(&v["ladder"])
            .filter(|row| command == "assurance" || text(&row["kind"]).starts_with("policy:"))
        {
            println!(
                "[{}] {}: {} — {}",
                text(&row["level"]),
                text(&row["id"]),
                text(&row["status"]),
                text(&row["provenance"])
            );
        }
    }
    if command == "assurance" {
        let mut declared = rows(&v["ladder"])
            .filter(|row| row["level"] == "declared")
            .peekable();
        if declared.peek().is_some() {
            println!("Unproven obligations:");
            for row in declared {
                println!("  {}: {}", text(&row["id"]), text(&row["next"]));
            }
        }
        for claim in rows(&v["claims"]) {
            println!(
                "{}: {} — {}",
                text(&claim["id"]),
                text(&claim["status"]),
                text(&claim["text"])
            );
            for check in rows(&claim["checks"]) {
                println!("  {}: {}", text(&check["id"]), text(&check["status"]));
            }
        }
    }
    for d in rows(&v["diagnostics"]) {
        println!(
            "{}:{} {}: {}",
            text(&d["location"]["path"]),
            d["location"]["line"],
            text(&d["code"]),
            text(&d["message"])
        );
    }
    for key in ["risks", "unknowns"] {
        for item in rows(&v[key]) {
            println!(
                "{key}: {} {}: {}",
                text(&item["path"]),
                text(&item["code"]),
                text(&item["message"])
            );
        }
    }
    for limitation in rows(&v["limitations"]) {
        println!("Scope: {}", text(limitation));
    }
}
