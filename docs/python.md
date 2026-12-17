# Python target calls

Python targets bind operations using `path.py::function` or
`path.py::Class.method`. The adapter reads syntax; it never imports Python code.
For example, these calls propagate a `db.read` on `orders` to `preview`:

```python
# app.py
from shop.orders import load as read

def preview():
    return read()

# shop/orders.py
from . import storage as db

def load():
    return db.query()

# shop/storage.py
def query():
    return cursor.execute("SELECT * FROM orders")
```

Absolute imports look for a unique `.py` or package `__init__.py` under the
repository root, `src/`, or `lib/`. Relative imports start at the importing
file's directory. Explicit imports, including aliases, dotted module names,
function-local imports and simple package re-exports, supply the local names.
An imported file is not a pool of unqualified functions. Re-export chains are
bounded; cycles, competing roots and wildcard bindings remain unknown.

The resolver follows local and nested functions, explicit class methods,
`self`/`cls` receivers, and simple instances such as `store = Store()`.
Construction itself points only to an explicit `__init__`; a missing constructor
is a gap, not a purity claim. Parameters, conflicting assignments and conditional
bindings can prevent a resolution even if an identically named declaration
exists. Binding checks are scope-wide, not control-flow analysis.

This is lexical evidence, not runtime dispatch. It does not model `sys.path`
changes, import-time side effects, inheritance, monkey-patching, arbitrary
decorators, dynamically computed attributes, or factory return types. Review
unknown calls alongside propagated effects before relying on conformance.
