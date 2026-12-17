use std::fs;
use vitrifi::{adapters, derived::DerivedProgram, java, target};

fn analyze(files: &[(&str, &str)]) -> DerivedProgram {
    let dir = tempfile::tempdir_in(".").unwrap();
    for (path, source) in files {
        fs::write(dir.path().join(path), source).unwrap();
    }
    let contract = target::parse(
        "Shop.target.vitrifi",
        r#"target feature Shop {
        purpose "Preview orders";
        cover typescript "app.tsx";
        boundary App typescript ["app.tsx"];
        operation preview() -> "?" {
            bind typescript "app.tsx::preview";
            effects []; dependencies [];
        }
    }"#,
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
fn tsx_to_js_through_renamed_exports_tracks_only_bound_calls() {
    let p = analyze(&[
        (
            "app.tsx",
            r#"import render, { read as retrieve } from './api.js';
            import * as store from './store.js';
            import './unrelated';
            export function preview() { return <p>{render(retrieve())}{store.count()}</p>; }"#,
        ),
        (
            "api.ts",
            r#"import { load as select } from './store.js';
            export { select as read };
            export { format as default } from './format';"#,
        ),
        (
            "store.js",
            r#"export function load() { return db.query('SELECT * FROM orders'); }
            export const count = () => missing();"#,
        ),
        (
            "format.ts",
            "export function format(x: string) { return x; }",
        ),
        (
            "unrelated.js",
            "export function retrieve() {} export function render() {}",
        ),
    ]);
    let op = &p.operations["app.tsx::preview"];
    assert_eq!(
        op.callees,
        ["format.ts::format", "store.js::count", "store.js::load"]
    );
    assert_eq!(op.effective_effects.len(), 1);
    assert_eq!(op.effective_effects[0].action, "db.read");
    assert_eq!(op.effective_effects[0].resource, "orders");
    assert_eq!(op.reachable_unknowns.len(), 1);
    assert_eq!(op.reachable_unknowns[0].expression, "missing");
}

#[test]
fn default_and_commonjs_bindings_follow_literal_modules() {
    let p = analyze(&[
        ("app.tsx","import load from './service'; export function preview() { return load(); }"),
        ("service.ts","export default function fetchOrders() { return lookup(); }\nimport { lookup } from './legacy.cjs';"),
        ("legacy.cjs",r#"const { read: select } = require('./store.cjs');
            const store = require('./store.cjs');
            function lookup() { return select() + store.count(); }
            exports.lookup = lookup;"#),
        ("store.cjs",r#"function queryOrders() { return db.query('DELETE FROM orders'); }
            function count() { return 1; }
            module.exports = { read: queryOrders, count };"#),
    ]);
    assert_eq!(
        p.operations["legacy.cjs::lookup"].callees,
        ["store.cjs::count", "store.cjs::queryOrders"]
    );
    let op = &p.operations["app.tsx::preview"];
    assert!(
        op.reachable_unknowns.is_empty(),
        "{:?}",
        op.reachable_unknowns
    );
    assert_eq!(op.effective_effects[0].action, "db.write");
}

#[test]
fn shadowed_dynamic_private_type_only_and_ambiguous_calls_stay_unknown() {
    let p = analyze(&[
        (
            "app.tsx",
            r#"import { load, hidden } from './store';
            import type { check } from './store';
            import * as store from './store';
            import { ambiguous } from './both';
            import { cycle } from './cycle';
            export function preview(load: () => string) {
                load(); hidden(); check(); store[key](); ambiguous(); cycle(); unbound();
            }"#,
        ),
        (
            "store.ts",
            r#"export function load() {} function hidden() {} export function check() {}
            export function unbound() {} export function ambiguous() {}"#,
        ),
        (
            "both.ts",
            "export * from './store'; export * from './other';",
        ),
        ("other.ts", "export function ambiguous() {}"),
        ("cycle.ts", "export { cycle } from './cycle';"),
    ]);
    let op = &p.operations["app.tsx::preview"];
    assert!(op.callees.is_empty(), "{:?}", op.callees);
    assert_eq!(op.reachable_unknowns.len(), 7);
}

#[test]
fn commonjs_dynamic_exports_do_not_pick_an_overwritten_function() {
    let p = analyze(&[
        (
            "app.tsx",
            r#"const data = require('./data.cjs');
            const render = require('./render.cjs');
            export function preview() { return render(data.load()); }"#,
        ),
        (
            "data.cjs",
            "function load() {} module.exports = { load, ...overrides };",
        ),
        (
            "render.cjs",
            "function display(value) { return value; } module.exports = display;",
        ),
    ]);
    let op = &p.operations["app.tsx::preview"];
    assert_eq!(op.callees, ["render.cjs::display"]);
    assert_eq!(op.reachable_unknowns.len(), 1);
    assert_eq!(op.reachable_unknowns[0].expression, "data.load");
}

#[test]
fn loop_and_catch_bindings_shadow_imports() {
    let p = analyze(&[
        (
            "app.tsx",
            r#"import { save } from './pure';
            export function preview(callbacks: Array<() => void>) {
                for (const save of callbacks) save();
            }
            function destructure(callbacks) {
                for (const { action: save } of callbacks) { save(); }
            }
            function iterate(callbacks) {
                for (let save = callbacks[0]; save; save = null) save();
            }
            function handle() {
                try {} catch ({ recover: save }) { save(); }
            }
            function unrelated(callbacks) {
                for (const { save: callback } of callbacks) save();
            }"#,
        ),
        ("pure.ts", "export function save() {}"),
    ]);
    for name in ["preview", "destructure", "iterate", "handle"] {
        let op = &p.operations[&format!("app.tsx::{name}")];
        assert!(op.callees.is_empty(), "{name}: {:?}", op.callees);
        assert_eq!(op.reachable_unknowns.len(), 1, "{name}");
        assert_eq!(op.reachable_unknowns[0].expression, "save");
    }
    assert_eq!(
        p.operations["app.tsx::unrelated"].callees,
        ["pure.ts::save"]
    );
}

#[test]
fn fetch_callback_is_not_a_known_network_intrinsic() {
    let p = analyze(&[(
        "app.tsx",
        "export function preview(fetch: Function) { return fetch('https://data.test'); }",
    )]);
    assert_eq!(
        p.operations["app.tsx::preview"].reachable_unknowns[0].expression,
        "fetch"
    );
}
