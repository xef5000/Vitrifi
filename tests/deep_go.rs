use std::fs;
use vitrifi::{adapters, derived::DerivedProgram, java, model::Location, target::TargetFeature};

fn analyze(files: &[(&str, &str)]) -> DerivedProgram {
    let root = tempfile::tempdir_in(".").unwrap();
    fs::write(root.path().join("go.mod"), "module example.com/cart\n").unwrap();
    for (path, source) in files {
        let path = root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    let target = TargetFeature {
        language: "go".into(),
        name: "Cart".into(),
        purpose: "Read carts".into(),
        path: "Cart.target.vitrifi".into(),
        covers: vec!["api/cart.go".into()],
        boundaries: vec![],
        resources: vec![],
        operations: vec![],
        location: Location {
            path: "Cart.target.vitrifi".into(),
            line: 1,
            column: 1,
        },
    };
    let options = java::Options {
        analyzer: Default::default(),
        classpath_file: Default::default(),
        source_root: Default::default(),
        java: Default::default(),
    };
    let analysis = adapters::analyze(root.path(), &[target], &options).unwrap();
    assert!(analysis.inputs.contains_key("go.mod"));
    assert!(
        analysis.program.diagnostics.is_empty(),
        "{:?}",
        analysis.program.diagnostics
    );
    analysis.program
}

#[test]
fn follows_package_functions_and_concrete_receivers_across_files() {
    let program = analyze(&[
        ("api/cart.go", r#"package api
import (
    db "example.com/cart/storage"
    "example.com/cart/v2"
)
func Show() {
    s := &db.Store{}
    fetch(s)
    s.Read()
    cache.Warm()
}
"#),
        ("api/helper.go", "package api\nimport store \"example.com/cart/storage\"\nfunc fetch(s *store.Store) { s.Read() }\n"),
        ("api/helper_test.go", "package api\nfunc fetch() {}\n"),
        ("storage/api.go", "package storage\ntype Store struct{}\nfunc (s *Store) Read() { s.load() }\n"),
        ("storage/load.go", "package storage\nimport \"os\"\nfunc (s Store) load() { os.ReadFile(\"cart.json\") }\n"),
        ("v2/api.go", "package cache\ntype Store struct{}\nfunc (s Store) Read() {}\nfunc Warm() {}\n"),
        ("elsewhere/helper.go", "package api\nfunc fetch() {}\n"),
    ]);
    let show = &program.operations["api/cart.go::Show"];
    assert_eq!(
        show.callees,
        [
            "api/helper.go::fetch",
            "storage/api.go::Store.Read",
            "v2/api.go::Warm"
        ]
    );
    assert!(
        show.reachable_unknowns.is_empty(),
        "{:?}",
        show.reachable_unknowns
    );
    let helper = &program.operations["api/helper.go::fetch"];
    assert_eq!(helper.callees, ["storage/api.go::Store.Read"]);
    assert_eq!(show.effective_effects, helper.effective_effects);
    assert_eq!(show.effective_effects.len(), 1);
    assert_eq!(show.effective_effects[0].action, "fs.read");
    assert_eq!(show.effective_effects[0].resource, "cart.json");
}

#[test]
fn dynamic_shadowed_and_ambiguous_calls_remain_explicit_gaps() {
    let program = analyze(&[
        (
            "api/cart.go",
            r#"package api
import db "example.com/cart/storage"
type Reader interface { Read() }
func Show(db Reader, fallback func()) {
    db.Read()
    fallback()
    platform()
}
func fallback() {}
func Direct() { db.Read() }
func Indirect(r Reader) { Show(r, fallback) }
"#,
        ),
        ("api/read_linux.go", "package api\nfunc platform() {}\n"),
        ("api/read_darwin.go", "package api\nfunc platform() {}\n"),
        (
            "storage/db.go",
            "package storage\nimport \"os\"\nfunc Read() { os.ReadFile(\"private.json\") }\n",
        ),
    ]);
    let show = &program.operations["api/cart.go::Show"];
    assert!(show.callees.is_empty());
    assert!(show.effective_effects.is_empty());
    let gaps: Vec<_> = show
        .reachable_unknowns
        .iter()
        .map(|g| g.expression.as_str())
        .collect();
    assert_eq!(gaps, ["db.Read", "fallback", "platform"]);
    assert_eq!(
        program.operations["api/cart.go::Indirect"].reachable_unknowns,
        show.reachable_unknowns
    );
    assert_eq!(
        program.operations["api/cart.go::Direct"].callees,
        ["storage/db.go::Read"]
    );
}
