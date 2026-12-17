use std::fs;
use vitrifi::{adapters, derived::DerivedProgram, java, target};

fn analyze(language: &str, files: &[(&str, &str)]) -> DerivedProgram {
    let root = tempfile::tempdir_in(".").unwrap();
    for (path, source) in files {
        let path = root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    let target = target::parse(
        "Cart.target.vitrifi",
        &format!(
            r#"target feature Cart {{
        purpose "Read carts";
        cover {language} "app.{language}";
        boundary App {language} ["app.{language}"];
        operation preview() -> "void" {{
            bind {language} "app.{language}::preview";
            effects []; dependencies [];
        }}
    }}"#
        ),
    )
    .unwrap();
    let options = java::Options {
        analyzer: Default::default(),
        classpath_file: Default::default(),
        source_root: Default::default(),
        java: Default::default(),
    };
    let program = adapters::analyze(root.path(), &[target], &options)
        .unwrap()
        .program;
    assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
    program
}

#[test]
fn c_follows_a_prototype_to_a_differently_named_implementation() {
    let p = analyze(
        "c",
        &[
            (
                "app.c",
                "#include \"include/cart.h\"\nvoid preview(void) { load(); }",
            ),
            ("include/cart.h", "void load(void);"),
            (
                "src/db.c",
                r#"#include "../include/cart.h"
static void query(void) {
    sqlite3_exec(db, /* statement */ "SELECT * FROM carts", 0, 0, 0);
}
void load(void) { query(); }"#,
            ),
            ("other.c", "void load(void) { remove(\"unrelated\"); }"),
        ],
    );
    let op = &p.operations["app.c::preview"];
    assert_eq!(op.callees, ["src/db.c::load"]);
    assert!(op.reachable_unknowns.is_empty());
    assert_eq!(op.effective_effects.len(), 1);
    assert_eq!(op.effective_effects[0].action, "db.read");
    assert_eq!(op.effective_effects[0].resource, "carts");
}

#[test]
fn cpp_resolves_qualified_methods_and_enclosing_namespace_before_global() {
    let p = analyze(
        "cpp",
        &[
            (
                "app.cpp",
                "#include \"cart.hpp\"\nvoid preview() { ::shop::Cart::save(); }",
            ),
            (
                "cart.hpp",
                "namespace shop { struct Cart { static void save(); }; }",
            ),
            (
                "cart.cc",
                r#"void persist() { remove("wrong"); }
namespace shop {
    void persist() {
        std::fopen("audit.log", "ab");
        PQexec(conn, R"sql(DELETE FROM carts)sql");
    }
    void Cart::save() { persist(); }
}"#,
            ),
        ],
    );
    let op = &p.operations["app.cpp::preview"];
    assert_eq!(op.callees, ["cart.cc::shop.Cart.save"]);
    assert_eq!(
        p.operations["cart.cc::shop.Cart.save"].callees,
        ["cart.cc::shop.persist"]
    );
    assert!(
        op.reachable_unknowns.is_empty(),
        "{:?}",
        op.reachable_unknowns
    );
    assert_eq!(
        op.effective_effects
            .iter()
            .map(|e| (e.action.as_str(), e.resource.as_str()))
            .collect::<Vec<_>>(),
        [("db.write", "carts"), ("fs.write", "audit.log")]
    );
}

#[test]
fn ambiguous_hidden_or_undeclared_implementations_do_not_supply_effects() {
    let p = analyze("c", &[
        ("app.c", "#include \"cart.h\"\nvoid preview(void) { load(); hidden(); other(); }"),
        ("cart.h", "void load(void);\n// void other(void);\nvoid hidden(void);"),
        ("cart.c", "void load(void) { remove(\"a\"); }\nstatic void hidden(void) {}\nvoid other(void) {}"),
        ("second.c", "#include \"cart.h\"\nvoid load(void) { remove(\"b\"); }"),
    ]);
    let op = &p.operations["app.c::preview"];
    assert!(op.callees.is_empty());
    assert!(op.effective_effects.is_empty());
    assert_eq!(op.reachable_unknowns.len(), 3);
}

#[test]
fn dynamic_resources_and_dispatch_propagate_as_gaps_not_guesses() {
    let p = analyze(
        "cpp",
        &[(
            "app.cpp",
            r#"void work(const char *path, const char *sql) {
    // remove("not-a-call");
    const char *sample = "fopen(whatever)";
    std::fopen(path, "r");
    sqlite3_exec(db, sql, 0, 0, 0);
    mysql_query(db, "SELECT * FROM carts; DELETE FROM carts");
    object->save();
}
void preview() { work(path, sql); }
"#,
        )],
    );
    let op = &p.operations["app.cpp::preview"];
    assert!(op.effective_effects.is_empty());
    assert_eq!(
        op.reachable_unknowns.len(),
        4,
        "{:?}",
        op.reachable_unknowns
    );
    assert!(op
        .reachable_unknowns
        .iter()
        .all(|gap| gap.operation_id == "app.cpp::work"));
}

#[test]
fn file_contract_distinguishes_literal_writes_from_reads_and_unknown_modes() {
    let contract = target::parse(
        "Cart.target.vitrifi",
        r#"target feature Cart {
        purpose "Read the cache";
        cover c "app.c";
        boundary App c ["app.c"];
        resource Cache file "cart.dat";
        operation preview() -> "void" {
            bind c "app.c::preview";
            effects [fs.read Cache]; dependencies [];
        }
    }"#,
    )
    .unwrap();
    for (mode, expected) in [
        ("\"rb\"", "passed"),
        ("\"wb\"", "failed"),
        ("mode", "incomplete"),
    ] {
        let src = format!(
            r#"static void load(void) {{ fopen("cart.dat", {mode}); }} void preview(void) {{ load(); }}"#
        );
        let p = analyze("c", &[("app.c", &src)]);
        let report = target::conform(std::slice::from_ref(&contract), &p);
        assert_eq!(report.status, expected, "{:?}", report.diagnostics);
    }
}

#[test]
fn posix_flags_are_structural_and_only_unambiguous_modes_are_known() {
    let p = analyze(
        "c",
        &[(
            "app.c",
            r#"void preview(void) {
    open("in", O_RDONLY | O_CLOEXEC);
    open("out", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    open("mixed", O_RDWR);
    open("dynamic", O_WRONLY | flags);
}"#,
        )],
    );
    let op = &p.operations["app.c::preview"];
    assert_eq!(
        op.effective_effects
            .iter()
            .map(|e| (e.action.as_str(), e.resource.as_str()))
            .collect::<Vec<_>>(),
        [("fs.read", "in"), ("fs.write", "out")]
    );
    assert_eq!(op.reachable_unknowns.len(), 2);
}

#[test]
fn a_missing_overload_body_does_not_make_the_remaining_definition_unique() {
    let p = analyze(
        "cpp",
        &[
            (
                "app.cpp",
                "#include \"cart.hpp\"\nvoid preview() { shop::load(7); }",
            ),
            (
                "cart.hpp",
                "namespace shop { void load(int); void load(const char *); }",
            ),
            (
                "cart.cpp",
                "namespace shop { void load(const char *path) { remove(path); } }",
            ),
        ],
    );
    let op = &p.operations["app.cpp::preview"];
    assert!(op.callees.is_empty());
    assert_eq!(op.reachable_unknowns[0].expression, "shop::load");
}

#[test]
fn bodyless_overloads_compete_with_visible_and_bridged_definitions() {
    for (caller, header, implementation) in [
        (
            "void preview() { load(7); }",
            "void load(int); inline void load(const char*) {}",
            "",
        ),
        (
            "void load(int); void preview() { load(7); }",
            "inline void load(const char*) {}",
            "",
        ),
        (
            "void preview() { void load(int); load(7); }",
            "inline void load(const char*) {}",
            "",
        ),
        (
            "void load(int); void load(const char*) {} void preview() { load(7); }",
            "",
            "",
        ),
        (
            "void preview() { load(7); }",
            "void load(int);",
            "void load(const char*) {}",
        ),
    ] {
        let app = format!("#include \"cart.hpp\"\n{caller}");
        let p = analyze(
            "cpp",
            &[
                ("app.cpp", &app),
                ("cart.hpp", header),
                ("cart.cpp", implementation),
            ],
        );
        let op = &p.operations["app.cpp::preview"];
        assert!(op.callees.is_empty(), "{caller}: {:?}", op.callees);
        assert_eq!(op.reachable_unknowns[0].expression, "load");
    }
}

#[test]
fn matching_redeclarations_can_omit_or_rename_parameters() {
    let p = analyze("cpp", &[
        ("app.cpp", "#include \"cart.hpp\"\nvoid load(const char *key); void preview() { load(\"a\"); }"),
        ("cart.hpp", "void load(const char*); inline void load(const char *value) {}"),
    ]);
    assert_eq!(p.operations["app.cpp::preview"].callees, ["cart.hpp::load"]);
}
