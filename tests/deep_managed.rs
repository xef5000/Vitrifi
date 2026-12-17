use std::fs;
use vitrifi::{adapters, derived::DerivedProgram, java, target};

fn analyze(language: &str, entry: &str, files: &[(&str, &str)]) -> DerivedProgram {
    let dir = tempfile::tempdir_in(".").unwrap();
    for (path, source) in files {
        fs::write(dir.path().join(path), source).unwrap();
    }
    let path = files[0].0;
    let contract = target::parse(
        "Checkout.target.vitrifi",
        &format!(
            r#"target feature Checkout {{
        purpose "Preview an order";
        cover {language} "{path}";
        boundary Api {language} ["{path}"];
        operation preview() -> "?" {{
            bind {language} "{path}::{entry}";
            effects []; dependencies [];
        }}
    }}"#
        ),
    )
    .unwrap();
    adapters::analyze(
        dir.path(),
        &[contract],
        &java::Options {
            analyzer: Default::default(),
            java: Default::default(),
            source_root: Default::default(),
            classpath_file: Default::default(),
        },
    )
    .unwrap()
    .program
}

#[test]
fn csharp_namespace_alias_static_import_and_ambiguous_types() {
    let program = analyze(
        "csharp",
        "Api.Preview",
        &[
            (
                "Api.cs",
                r#"using Store;
using Shadow;
using Orders = Store.Orders;
using static Store.Log;
namespace Front;
class Api {
    public void Preview() { Orders.Load(); Audit(); }
    public void Uncertain() { Duplicate.Save(); Missing.Save(); }
}"#,
            ),
            (
                "Storage.cs",
                r#"namespace Store {
    class Orders { public static void Load() { Data.Read(); } }
    class Log { public static void Audit() { System.IO.File.AppendAllText("log.txt", "ok"); } }
    class Duplicate { public static void Save() {} }
}"#,
            ),
            (
                "Backend.cs",
                r#"namespace Store;
class Data {
    public static void Read() { db.Query<int>("SELECT id FROM orders"); }
}"#,
            ),
            (
                "Other.cs",
                r#"namespace Shadow;
class Orders { public static void Load() {} }
class Duplicate { public static void Save() {} }"#,
            ),
        ],
    );
    let preview = &program.operations["Api.cs::Api.Preview"];
    assert!(preview.reachable_unknowns.is_empty(), "{preview:?}");
    assert_eq!(
        preview
            .effective_effects
            .iter()
            .map(|e| (e.action.as_str(), e.resource.as_str()))
            .collect::<Vec<_>>(),
        [("db.read", "orders"), ("fs.write", "log.txt")]
    );
    let uncertain = &program.operations["Api.cs::Api.Uncertain"];
    assert!(uncertain.callees.is_empty());
    assert_eq!(uncertain.reachable_unknowns.len(), 2);
}

#[test]
fn kotlin_aliases_and_same_package_calls_propagate_effects_and_gaps() {
    let program = analyze(
        "kotlin",
        "preview",
        &[
            (
                "Api.kt",
                r#"package front
import storage.Orders as Repo
import storage.audit as record
fun preview() {
    Repo.load()
    record()
}
fun unresolved() {
    Orders.load()
    audit()
}
"#,
            ),
            (
                "Storage.kt",
                r#"package storage
import java.io.File
object Orders {
    fun load() = update()
}
fun audit() {
    File("audit.log").appendText("ok")
}
"#,
            ),
            (
                "Backend.kt",
                r#"package storage
fun update() {
    db.executeUpdate("UPDATE orders SET state = 1")
    db.executeQuery("SELECT * FROM $table")
}
"#,
            ),
            ("Other.kt", "package other\nfun update() {}\n"),
        ],
    );
    let preview = &program.operations["Api.kt::preview"];
    assert_eq!(
        preview
            .effective_effects
            .iter()
            .map(|e| (e.action.as_str(), e.resource.as_str()))
            .collect::<Vec<_>>(),
        [("db.write", "orders"), ("fs.write", "audit.log")],
        "{preview:?}"
    );
    assert!(preview
        .reachable_unknowns
        .iter()
        .any(|u| u.expression == "db.executeQuery"));
    let unresolved = &program.operations["Api.kt::unresolved"];
    assert!(unresolved.callees.is_empty());
    assert_eq!(unresolved.reachable_unknowns.len(), 2);
}

#[test]
fn dynamic_arguments_are_not_literal_resources() {
    for (language, path, symbol, source) in [
        (
            "csharp",
            "Api.cs",
            "Api.Preview",
            r#"class Api {
    public void Preview() {
        // File.ReadAllText("fake");
        File.ReadAllText("prefix" + path);
        db.Execute($"DELETE FROM {table}");
    }
}"#,
        ),
        (
            "kotlin",
            "Api.kt",
            "preview",
            r#"fun preview() {
    // db.execute("DELETE FROM orders")
    File("prefix" + path).readText()
    db.execute("DELETE FROM " + table)
}
"#,
        ),
    ] {
        let program = analyze(language, symbol, &[(path, source)]);
        let op = &program.operations[&format!("{path}::{symbol}")];
        assert!(op.effective_effects.is_empty(), "{op:?}");
        assert!(op
            .reachable_unknowns
            .iter()
            .any(|u| u.expression.starts_with("db.")));
        assert!(op
            .reachable_unknowns
            .iter()
            .any(|u| u.expression.contains("readText") || u.expression.contains("ReadAllText")));
    }
}

#[test]
fn named_types_resolve_independently_of_the_filename() {
    for (language, caller, entry, source, provider, body, expected) in [
        (
            "csharp",
            "Api.cs",
            "Api.Preview",
            r#"using Store;
namespace Front;
class Api { public void Preview() { Orders.Load(); } }"#,
            "Repository.cs",
            r#"using Disk = System.IO.File;
namespace Store;
class Orders { public static void Load() { Disk.ReadAllText("orders.csv"); } }"#,
            "Orders.Load",
        ),
        (
            "kotlin",
            "Api.kt",
            "Api.preview",
            r#"package front
import store.*
class Api {
    fun preview(): String = Orders.load()
}
"#,
            "Repository.kt",
            r#"package store
import java.io.File as Disk
object Orders {
    fun load() = Disk("orders.csv").readText()
}
"#,
            "Orders.load",
        ),
    ] {
        let program = analyze(language, entry, &[(caller, source), (provider, body)]);
        let op = &program.operations[&format!("{caller}::{entry}")];
        assert_eq!(op.callees, [format!("{provider}::{expected}")], "{op:?}");
        assert_eq!(op.effective_effects.len(), 1, "{op:?}");
        assert_eq!(op.effective_effects[0].resource, "orders.csv");
        assert_eq!(op.effective_effects[0].action, "fs.read");
        let ty = if language == "csharp" {
            "void"
        } else {
            "String"
        };
        let mut contract = target::parse(
            "Checkout.target.vitrifi",
            &format!(
                r#"target feature Checkout {{
            purpose "Preview an order";
            cover {language} "{caller}";
            boundary Api {language} ["{caller}"];
            boundary Store {language} ["{provider}"];
            resource Orders file "orders.csv";
            operation preview() -> "{ty}" {{
                bind {language} "{caller}::{entry}";
                effects [fs.read Orders]; dependencies [Store];
            }}
        }}"#
            ),
        )
        .unwrap();
        let report = target::conform(std::slice::from_ref(&contract), &program);
        assert_eq!(report.status, "passed", "{:?}", report.diagnostics);
        contract.operations[0].effects.clear();
        assert_eq!(target::conform(&[contract], &program).status, "failed");
    }
}

#[test]
fn callbacks_shadow_methods_only_in_their_lexical_scope() {
    for (language, path, source) in [
        (
            "csharp",
            "Api.cs",
            r#"class Api {
            private void Save() {}
            public void Preview(System.Action Save) { Save(); }
            public void Local() { System.Action Save = () => {}; Save(); }
            public void Explicit(System.Action Save) { this.Save(); }
            public void Sibling() { { System.Action Save = () => {}; } Save(); }
            public void Mixed() { { System.Action Save = () => {}; Save(); } Save(); }
        }"#,
        ),
        (
            "kotlin",
            "Api.kt",
            r#"class Api {
            private fun Save() {}
            fun Preview(Save: () -> Unit) { Save() }
            fun Local() { val Save = {}; Save() }
            fun Explicit(Save: () -> Unit) { this.Save() }
            fun Sibling() { if (true) { val Save = {} }; Save() }
            fun Mixed() { if (true) { val Save = {}; Save() }; Save() }
        }
"#,
        ),
    ] {
        let program = analyze(language, "Api.Preview", &[(path, source)]);
        for method in ["Preview", "Local"] {
            let op = &program.operations[&format!("{path}::Api.{method}")];
            assert!(op.callees.is_empty(), "{op:?}");
            assert_eq!(op.reachable_unknowns.len(), 1, "{op:?}");
            assert_eq!(op.reachable_unknowns[0].expression, "Save");
        }
        let mixed = &program.operations[&format!("{path}::Api.Mixed")];
        assert_eq!(mixed.callees, [format!("{path}::Api.Save")]);
        assert_eq!(mixed.reachable_unknowns.len(), 1);
        for method in ["Explicit", "Sibling"] {
            let op = &program.operations[&format!("{path}::Api.{method}")];
            assert_eq!(op.callees, [format!("{path}::Api.Save")], "{op:?}");
            assert!(op.reachable_unknowns.is_empty());
        }
    }
}
