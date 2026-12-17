use std::fs;
use vitrifi::{adapters, derived::DerivedProgram, derived_model::CallResolution, java, target};

fn analyze(files: &[(&str, &str)]) -> DerivedProgram {
    let root = tempfile::tempdir_in(".").unwrap();
    for (path, source) in files {
        let path = root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    let target = target::parse(
        "Orders.target.vitrifi",
        r#"target feature Orders {
        purpose "Write a receipt";
        cover rust "src/lib.rs";
        boundary Orders rust ["src/lib.rs"];
        operation submit() -> "?" {
            bind rust "src/lib.rs::submit";
            effects []; dependencies [];
        }
    }"#,
    )
    .unwrap();
    adapters::analyze(
        root.path(),
        &[target],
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
fn follows_grouped_aliases_module_files_and_impl_calls() {
    let program = analyze(&[
        (
            "src/lib.rs",
            r#"mod orders;
            use crate::orders::{self as shop, storage::{Writer as Sink, audit as record}};
            pub fn submit() { shop::save(); record(); Sink::flush(); }
        "#,
        ),
        (
            "src/orders/mod.rs",
            r#"pub mod storage;
            pub fn save() { storage::write(&storage::Writer); }
            pub fn notify() { crate::orders::storage::audit(); }
        "#,
        ),
        (
            "src/orders/storage.rs",
            r#"pub struct Writer;
            pub fn write(writer: &Writer) { writer.save(); }
            impl Writer {
                fn save(&self) { self.commit(); }
                fn commit(&self) { Self::flush(); }
                pub fn flush() { super::notify(); }
            }
            pub fn audit() { let _ = std::fs::write("receipt.txt", b"ok"); }
        "#,
        ),
    ]);
    let submit = &program.operations["src/lib.rs::submit"];
    assert!(
        submit.reachable_unknowns.is_empty(),
        "{:?}",
        submit.reachable_unknowns
    );
    assert_eq!(
        submit.callees,
        [
            "src/orders/mod.rs::save",
            "src/orders/storage.rs::Writer.flush",
            "src/orders/storage.rs::audit"
        ]
    );
    let save = &program.operations["src/orders/mod.rs::save"];
    assert_eq!(save.effective_effects.len(), 1);
    assert_eq!(save.effective_effects[0].resource, "receipt.txt");
    assert_eq!(save.effective_effects[0].action, "fs.write");
}

#[test]
fn conflicting_bindings_unsupported_receivers_and_unknown_paths_are_gaps() {
    let program = analyze(&[
        (
            "src/lib.rs",
            r#"mod a; mod b; mod conflict;
            use crate::a::save as put;
            use crate::b::save as put;
            pub fn submit() { put(); save(); conflict::save(); external::save(); }
            fn dynamic(x: &dyn Storage, save: fn()) { x.save(); save(); }
            fn save_local() {}
            fn shadow() { let save_local = || {}; save_local(); }
        "#,
        ),
        ("src/a.rs", "pub fn save() {}"),
        ("src/b.rs", "pub fn save() {}"),
        ("src/conflict.rs", "pub fn save() {}"),
        ("src/conflict/mod.rs", "pub fn save() {}"),
        ("src/external.rs", "pub fn save() {}"),
    ]);
    for (name, count) in [("submit", 4), ("dynamic", 2), ("shadow", 1)] {
        let op = &program.operations[&format!("src/lib.rs::{name}")];
        assert_eq!(op.reachable_unknowns.len(), count, "{:?}", op.source.calls);
        assert!(op
            .source
            .calls
            .iter()
            .all(|c| c.resolution == CallResolution::Unknown && c.target.is_none()));
    }
}

#[test]
fn inline_imports_are_scoped_and_super_can_cross_module_boundaries() {
    let program = analyze(&[
        (
            "src/lib.rs",
            r#"mod orders;
            fn audit() { let _ = std::fs::read("orders.log"); }
            pub fn submit() { orders::nested::save(); }
        "#,
        ),
        (
            "src/orders.rs",
            r#"pub mod nested {
                use super::super::audit as log;
                pub fn save() { log(); }
            }
            pub fn outside() { log(); }
        "#,
        ),
    ]);
    let submit = &program.operations["src/lib.rs::submit"];
    assert!(
        submit.reachable_unknowns.is_empty(),
        "{:?}",
        submit.reachable_unknowns
    );
    assert_eq!(submit.effective_effects[0].resource, "orders.log");
    let outside = &program.operations["src/orders.rs::outside"];
    assert_eq!(outside.reachable_unknowns[0].expression, "log");
}
