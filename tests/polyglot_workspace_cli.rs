use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_vitrifi"))
        .args(args)
        .args(["--json", "--root"])
        .arg(root)
        .env("VITRIFI_JAVA", "unavailable")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn typed_ownership_round_trips_through_map_contract_generation_and_check() {
    let tmp = tempfile::tempdir_in(".").unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("shop")).unwrap();
    fs::write(root.join("shop.java"), "class shop { class cart {} }").unwrap();
    fs::write(root.join("shop.py"), "def unrelated(): pass\n").unwrap();
    fs::write(root.join("shop.ts"), "export function unrelated() {}\n").unwrap();
    let cases = [
        (
            "Cart",
            "python",
            "shop/cart.py",
            "def load():\n    return open('catalog')\n",
            "file",
            "fs.read",
            "catalog",
        ),
        (
            "Prices",
            "typescript",
            "shop/prices.ts",
            "export function load() { return fetch('https://prices.test'); }",
            "url",
            "http.request",
            "https://prices.test",
        ),
    ];
    for (name, lang, file, code, kind, action, resource) in cases {
        fs::write(root.join(file), code).unwrap();
        fs::write(root.join(format!("{name}.target.vitrifi")),format!(r#"target feature {name} {{
          purpose "Load catalog data"; cover {lang} "{file}";
          boundary Api {lang} ["{file}"]; resource {name}Data {kind} "{resource}";
          operation load() -> "?" {{ bind {lang} "{file}::load"; effects [{action} {name}Data]; dependencies []; }}
        }}"#)).unwrap();
    }
    let map = run(root, &["map"]);
    for (name, lang, file, _, kind, _, _) in cases {
        let contract = run(root, &["contract", file]);
        for view in [&map, &contract] {
            let feature = view["features"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["name"] == name)
                .unwrap();
            assert_eq!(feature["coverage"], json!([{"language":lang,"unit":file}]));
            assert_eq!(feature["operations"][0]["language"], lang);
            assert_eq!(feature["resources"][0]["kind"], kind);
            assert!(view["ownership"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["feature"] == name && o["via"] == "binding:load" && o["path"] == file));
        }
        assert_eq!(run(root, &["impact", file])["owners"], json!([name]));
    }
    for unrelated in ["shop.py", "shop.ts", "shop.java"] {
        assert_eq!(run(root, &["impact", unrelated])["owners"], json!([]));
    }
    for args in [
        vec!["generate"],
        vec!["generate", "--check"],
        vec!["conform"],
        vec!["check"],
    ] {
        run(root, &args);
    }
    let view = run(root, &["assurance"]);
    for (name, ..) in cases {
        assert!(
            view["ladder"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["feature"] == name
                    && c["level"] == "conformed"
                    && c["status"] != "stale"),
            "{view}"
        );
    }
}

#[test]
fn same_line_calls_have_distinct_owners_and_chains_keep_unknowns() {
    let tmp = tempfile::tempdir_in(".").unwrap();
    let root = tmp.path();
    let src="export function a() { fs.readFile('a'); } export function b() { fs.readFile('b').mutate(); }";
    fs::write(root.join("app.ts"), src).unwrap();
    fs::write(root.join("Catalog.target.vitrifi"),r#"target feature Catalog { purpose "Read files"; cover typescript "app.ts"; boundary Api typescript ["app.ts"]; resource A file "a"; resource B file "b";
    operation a() -> "?" {bind typescript "app.ts::a"; effects [fs.read A]; dependencies [];}
    operation b() -> "?" {bind typescript "app.ts::b"; effects [fs.read B]; dependencies [];}}
    "#).unwrap();
    let set = vitrifi::targets::load(&root.canonicalize().unwrap(), &[]).unwrap();
    let analysis = vitrifi::adapters::analyze(
        root,
        &set.features,
        &vitrifi::java::Options {
            java: Default::default(),
            analyzer: Default::default(),
            source_root: Default::default(),
            classpath_file: Default::default(),
        },
    )
    .unwrap();
    for letter in ["a", "b"] {
        let op = &analysis.program.operations[&format!("app.ts::{letter}")];
        assert_eq!(op.effective_effects.len(), 1);
        assert_eq!(op.effective_effects[0].resource, letter);
        assert_eq!(op.reachable_unknowns.is_empty(), letter == "a");
    }
}
