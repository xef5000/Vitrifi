# C and C++ source analysis

Use `cover c "app.c";` or `cover cpp "app.cpp";` in a target. Bind definitions by repository path and dotted host symbol, for example `bind cpp "app.cpp::shop.Cart.save";`. Analysis reads both C and C++ sources, without compiling or executing them. `.h` uses the C host grammar; prefer `.hpp`, `.hh` or `.hxx` for C++ declarations.

## Calls across files

A relative, quoted include exposes definitions in that file. A function prototype in the included header also connects to a non-static implementation with the same scoped name when either:

- the implementation is alongside the header and has the same stem (`cart.hpp` and `cart.cc`), or
- the implementation itself includes that same header by a resolved quoted path (`src/db.c` includes `../include/cart.h`).

A prototype alone does not establish a callable body. Competing parameter signatures in the caller, included headers or matched source keep the call unknown, even when only one overload has a body. Matching redeclarations may omit or rename parameters. The resolver considers enclosing scopes from inner to outer, respects `::` at the start of a call, and confines `this->method()` to its owner. Multiple definitions or overloads, arbitrary object receivers, indirect calls and missing implementations remain unknown. A matching basename elsewhere in the repository is not enough.

## Resource evidence

Tree-sitter call sites provide source positions and literal resources. For example, a helper that calls `std::fopen("audit.log", "ab")` contributes `fs.write` on `audit.log` to its resolved callers. Declare this as `resource Log file "audit.log";` and permit it with `effects [fs.write Log];`. `sqlite3_exec(db, "SELECT * FROM carts", 0, 0, 0)` contributes `db.read` on `carts`. The SQL classifier also handles literal second arguments of `mysql_query`, `PQexec` and `PQexecParams`. Preparing a statement alone is not modeled as execution.

File recognition includes `fopen`/`freopen` (also `std::`), simple POSIX opens and directory operations, removal, selected `std::filesystem` calls and explicit `std::ifstream(...)` / `std::ofstream(...)` call expressions. Mixed or dynamic modes, computed paths, escaped ordinary literals and SQL outside the shared grammar are gaps, not permission-derived identities. C++ raw string literals are supported.

This is lexical evidence, not compiler attribution. It does not run the preprocessor, follow include search paths or transitive includes, infer receiver types, expand namespace aliases or `using` directives, check ABI/signatures or prove linkage. Stream variable declarations (rather than call expressions) are not indexed as calls. Library names can be shadowed. Unmodeled syntax and missing effects are not proof of purity.
