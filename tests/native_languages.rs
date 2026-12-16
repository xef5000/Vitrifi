use std::fs;
use vitrifi::{
    compiler::compile,
    host::{analyze, resolve_import},
    model::HostFile,
};

fn parsed(path: &str, source: &str) -> HostFile {
    let file = analyze(path, source);
    assert!(
        file.diagnostics.is_empty(),
        "{path}: {:?}",
        file.diagnostics
    );
    file
}

#[test]
fn native_bindings_and_disallowed_imports_use_real_syntax() {
    let cases = [
        ("go", "api/cart.go", "package api\nimport s \"example.org/app/store\"\ntype Cart struct {}\nfunc (x *Cart) Save() { s.Save() }\n", "Cart.Save", "s.Save", "store/save.go", "package store\nfunc Save() {}\n"),
        ("rust", "api/lib.rs", "use crate::store::{save as persist};\nimpl Cart { fn save(&self) { persist(); } }", "Cart.save", "persist", "api/store.rs", "pub fn save() {}"),
        ("c", "api/cart.c", "#include \"../store/save.h\"\nint *save(void) { return persist(); }", "save", "persist", "store/save.h", "int *persist(void);"),
        ("cpp", "api/cart.cpp", "#include \"../store/save.h\"\nnamespace api { void Cart::save() { persist(); } }", "api.Cart.save", "persist", "store/save.h", "void persist(void);"),
        ("csharp", "api/Cart.cs", "using Store;\nnamespace Api; class Cart { void Save() { Db.Save(); } }", "Cart.Save", "Db.Save", "store/Db.cs", "namespace Store { class Db {} }"),
        ("kotlin", "api/Cart.kt", "package api\nimport store.save as persist\nclass Cart {\n fun save() = persist()\n}\n", "Cart.save", "persist", "store/Db.kt", "package store\nfun save() {}\n"),
        ("php", "api/Cart.php", "<?php use Store\\Db as D;\nclass Cart { function save() { D::save(); } }", "Cart.save", "D::save", "store/Db.php", "<?php namespace Store; class Db {}"),
    ];
    for (lang, caller, source, symbol, call, target, dependency) in cases {
        let dir = tempfile::tempdir_in(".").unwrap();
        let root = dir.path();
        fs::create_dir(root.join("api")).unwrap();
        fs::create_dir(root.join("store")).unwrap();
        fs::write(root.join(caller), source).unwrap();
        fs::write(root.join(target), dependency).unwrap();
        if lang == "go" {
            fs::write(root.join("go.mod"), "module example.org/app\n").unwrap();
        }
        fs::write(
            root.join("feature.vitrifi"),
            format!(
                r#"feature Cart {{
            boundary Api ["./{caller}"] allows [];
            boundary Store ["./{target}"] allows [];
            operation save() -> Unit {{ bind {lang} "./{caller}" symbol "{symbol}"; effects []; }}
        }}"#
            ),
        )
        .unwrap();
        let program = compile(root, None).unwrap();
        let codes = program
            .diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            codes,
            ["BOUNDARY_VIOLATION"],
            "{lang}: {:?}",
            program.diagnostics
        );
        if lang == "go" {
            assert!(program.inputs.contains_key("go.mod"));
        }
        let file = program
            .host_files
            .iter()
            .find(|f| f.path == caller)
            .unwrap();
        let definition = file.symbols.iter().find(|s| s.name == symbol).unwrap();
        assert_eq!(definition.calls, [call], "{lang}");
        assert!(!definition.signature.contains(call), "{lang}");
        assert!(program
            .edges
            .iter()
            .any(|edge| edge.relation == "imports" && edge.from == caller && edge.to == target));
    }
}

#[test]
fn unresolved_or_computed_paths_do_not_invent_dependencies() {
    let c = parsed(
        "app.c",
        "#include <store.h>\n#include HEADER\n// #include \"store.h\"\n",
    );
    assert_eq!(c.imports.len(), 1);
    assert!(resolve_import(&c, &c.imports[0], &[parsed("store.h", "")]).is_empty());
    let php = parsed(
        "api/app.php",
        r#"<?php require_once('../store.php'); include "$path"; require $dir . '/store.php';"#,
    );
    assert_eq!(php.imports.len(), 1);
    assert_eq!(
        resolve_import(&php, &php.imports[0], &[parsed("store.php", "<?php")]),
        ["store.php"]
    );
    let rust = parsed("src/lib.rs", "mod store; use external::store;");
    let inventory = [parsed("src/store.rs", ""), parsed("src/store/mod.rs", "")];
    assert_eq!(rust.imports.len(), 2);
    for import in &rust.imports {
        assert!(resolve_import(&rust, import, &inventory).is_empty());
    }
}

#[test]
fn grouped_aliases_and_wildcards_retain_original_imports() {
    for (path, source, expected) in [
        (
            "app.go",
            "package app\nimport (\n _ `store`\n s \"store/sub\"\n)\n",
            vec!["store", "store/sub"],
        ),
        (
            "app.rs",
            "use crate::store::{self, save as persist, sub::{A,B}};",
            vec![
                "crate::store",
                "crate::store::save",
                "crate::store::sub::A",
                "crate::store::sub::B",
            ],
        ),
        (
            "app.php",
            r#"<?php use Store\{Cart as C, Db};"#,
            vec![r"Store\Cart", r"Store\Db"],
        ),
        ("app.kt", "import store.*\n", vec!["store.*"]),
        (
            "app.cs",
            "using D = Store.Db; using static Store.Cart;",
            vec!["Store.Db", "Store.Cart"],
        ),
    ] {
        let file = parsed(path, source);
        assert_eq!(
            file.imports
                .iter()
                .map(|i| i.module.as_str())
                .collect::<Vec<_>>(),
            expected,
            "{path}"
        );
    }
}
