use std::fs;
use vitrifi::{adapters, derived::DerivedProgram, java, target};

fn analyze(app: &str, modules: &[(&str, &str)]) -> DerivedProgram {
    let dir = tempfile::tempdir_in(".").unwrap();
    let root = dir.path();
    fs::write(root.join("app.py"), app).unwrap();
    for (name, source) in modules {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    let contract = target::parse(
        "Shop.target.vitrifi",
        r#"target feature Shop {
          purpose "Read orders";
          cover python "app.py";
          boundary App python ["app.py"];
          operation preview() -> "?" {
            bind python "app.py::preview";
            effects []; dependencies [];
          }
        }"#,
    )
    .unwrap();
    adapters::analyze(
        root,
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
fn package_aliases_reexports_and_relative_calls_propagate_sql() {
    let program = analyze(
        "import shop.orders as storage\nfrom shop import (fetch as read,)\nimport shop.orders\ndef preview():\n    return storage.load(), read(), shop.orders.load()\n",
        &[
            ("src/shop/__init__.py", "from .orders import load as fetch\n"),
            ("src/shop/orders.py", "from . import db as sql\ndef load(): return sql.query()\n"),
            ("src/shop/db.py", "def query(): cursor.execute('SELECT * FROM orders')\n"),
            ("other.py", "def load(): pass\n"),
        ],
    );
    let preview = &program.operations["app.py::preview"];
    assert_eq!(preview.callees, ["src/shop/orders.py::load"]);
    assert!(preview.reachable_unknowns.is_empty(), "{preview:?}");
    assert_eq!(preview.effective_effects[0].action, "db.read");
    assert_eq!(preview.effective_effects[0].resource, "orders");
}

#[test]
fn instance_and_class_methods_use_their_own_class() {
    let program = analyze(
        r#"
class Orders:
    def __init__(self): pass
    def load(self): return self._read()
    def _read(self): return Orders.query()
    @classmethod
    def query(cls): return cls._query()
    @staticmethod
    def _query(): cursor.execute('DELETE FROM orders')
class Other:
    def _read(self): pass

def preview():
    orders = Orders()
    return orders.load(), Orders().load()
"#,
        &[],
    );
    let preview = &program.operations["app.py::preview"];
    assert!(preview.reachable_unknowns.is_empty(), "{preview:?}");
    assert_eq!(preview.effective_effects[0].action, "db.write");
    assert_eq!(
        program.operations["app.py::Orders.load"].callees,
        ["app.py::Orders._read"]
    );
}

#[test]
fn shadowed_unbound_and_dynamic_receivers_remain_unknown() {
    let program = analyze(
        r#"
from store import load as read
import store as backend
class Orders:
    def load(self): pass
    def run(self): return load()
def preview(read, obj):
    backend = obj
    Orders.load = obj
    return read(), backend.load(), load(), Orders.load(), obj.load(), getattr(obj, 'load')()
"#,
        &[(
            "store.py",
            "def load(): cursor.execute('SELECT * FROM orders')\n",
        )],
    );
    let preview = &program.operations["app.py::preview"];
    assert!(preview.callees.is_empty(), "{preview:?}");
    assert!(preview.effective_effects.is_empty());
    for expression in [
        "read",
        "backend.load",
        "load",
        "obj.load",
        "Orders.load",
        "getattr(obj, 'load')",
    ] {
        assert!(
            preview
                .reachable_unknowns
                .iter()
                .any(|call| call.expression == expression),
            "{expression}: {preview:?}"
        );
    }
    assert_eq!(
        program.operations["app.py::Orders.run"].reachable_unknowns[0].expression,
        "load"
    );
}

#[test]
fn competing_roots_conflicting_bindings_and_reexport_cycles_do_not_guess() {
    let program = analyze(
        r#"
from store import load
from a import read
from b import read
from cycle import fetch
def preview(): return load(), read(), fetch()
"#,
        &[
            ("store.py", "def load(): pass\n"),
            ("src/store.py", "def load(): pass\n"),
            ("a.py", "def read(): pass\n"),
            ("b.py", "def read(): pass\n"),
            ("cycle/__init__.py", "from .api import fetch\n"),
            ("cycle/api.py", "from . import fetch\n"),
        ],
    );
    let preview = &program.operations["app.py::preview"];
    assert!(preview.callees.is_empty(), "{preview:?}");
    assert_eq!(preview.reachable_unknowns.len(), 3, "{preview:?}");
}

#[test]
fn function_local_aliases_do_not_leak_and_dotted_imports_share_a_package() {
    let program = analyze(
        r#"
import shop.tax, shop.orders
def preview():
    from shop.orders import load as local
    return shop.tax.rate(), shop.orders.load(), local()
def other(): return local()
"#,
        &[
            ("shop/orders.py", "def load(): pass\n"),
            ("shop/tax.py", "def rate(): pass\n"),
        ],
    );
    let preview = &program.operations["app.py::preview"];
    assert!(preview.reachable_unknowns.is_empty(), "{preview:?}");
    assert_eq!(
        preview.callees,
        ["shop/orders.py::load", "shop/tax.py::rate"]
    );
    assert_eq!(
        program.operations["app.py::other"].reachable_unknowns[0].expression,
        "local"
    );
}

#[test]
fn builtin_spelling_does_not_hide_a_callback() {
    let p = analyze("def preview(open):\n    return open('catalog')\n", &[]);
    assert_eq!(
        p.operations["app.py::preview"].reachable_unknowns[0].expression,
        "open"
    );
}
