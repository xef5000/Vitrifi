# Native effect evidence

`vitrifi::effects::analyze(language, source)` walks Tree-sitter call sites in source order for `python`, `javascript`, `typescript`, `tsx`, `go`, `rust`, [C/C++](cpp.md) and [C#/Kotlin](managed.md). It returns the one-based starting `line` and byte `column`, syntactic `call`, `operation`, and optional `resource`. For example, `db.execute("SELECT id FROM App.Users WHERE id = ?", args)` in Python produces:

```json
{"line":1,"column":1,"call":"db.execute","operation":"db.read","resource":"app.users"}
```

## SQL

The catalog inspects Python `execute`, `executemany`, `executescript`; JS/TS `query`, `execute`, `executeQuery`; Go `Query`, `QueryRow`, `Exec` and their `Context` variants; and Rust `query`, `query_one`, `query_opt`, `execute`, `execute_batch` and selected `sqlx` functions/macros. It inspects the first argument, except after Go's context argument or the type in `sqlx::query_as!`.

Only a complete, single-table literal statement is classified:

- `db.read`: `SELECT *` or a comma-separated column list `FROM` a table.
- `db.write`: `INSERT INTO` with one `VALUES` tuple, `UPDATE` with scalar assignments, or `DELETE FROM`.
- `db.unknown`: a recognized SQL call with dynamic or unsupported SQL. The resource is absent. No SQL text or bound parameters are included in the result.

Table names are unquoted ASCII identifiers with at most one schema prefix, normalized to lowercase. Optional `WHERE` clauses support simple comparisons and `IS [NOT] NULL` joined by `AND` or `OR`. Scalars include numbers, booleans, `NULL`, `?`, `$1`, `:name` and `%s`. A final semicolon is allowed. Joins, nested queries, functions, quoted values, comments and additional statements are outside the grammar. See [shared SQL vectors](sql.md) for documented differences from Java/JDBC; neither classifier validates a dialect.

## Library calls

| Operation | Example spellings | Resource |
| --- | --- | --- |
| `fs.read`, `fs.write` | Python `open`, Node `fs.promises.readFile`, Go `os.WriteFile`, Rust `std::fs::read_to_string` | Literal path |
| `fs.unknown` | Python `open(path, mode)` with dynamic or unsupported mode | Literal path if available |
| `http.request` | `requests.get`, `fetch`, `axios.post`, `http.Get`, `reqwest::get` | Literal URL without query or fragment; URLs containing `@` in the retained portion are omitted |
| `process.spawn` | `subprocess.run`, `child_process.spawn`, `exec.Command`, `Command::new` | None; command arguments are not reported |
| `message.publish` | `producer.send`, `broker.publish`, `publisher.Publish` | Literal first argument if available |

A missing resource is not a wildcard or proof of a known destination. String interpolation, concatenation and most escape sequences are not evaluated. Paths, topics and URL paths can appear in output; avoid embedding sensitive values in those names.

These are **candidate effects**, not proof of execution. Matching is by syntax and spelling, not import or type resolution. Shadowed functions may match; aliases, indirect calls, complex receivers and unsupported APIs may not. Constructors such as `exec.Command` signal intent even if the command is never started. Unsupported languages produce no matches. Neither an empty result nor a parser's recovery from malformed input establishes that a function is pure.
