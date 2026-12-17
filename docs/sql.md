# Bounded SQL classification

`vitrifi::effects::classify_sql(&str)` inspects a complete literal statement. It returns `(operation, table)`, for example `("db.read", Some("shop.carts"))` for `SELECT id FROM Shop.Carts WHERE id = ?`. Unknown input yields `("db.unknown", None)` rather than a partial table match. No query text or bind values are returned. [Source analysis](effects.md) handles dynamic arguments separately.

The common subset exercised against Java's `dev.vitrifi.api.SqlClassifier` includes:

- `SELECT *` or a list of bare columns `FROM` one table (`db.read`).
- `INSERT INTO` with a column list and one `VALUES` tuple, `UPDATE` with scalar assignments, and `DELETE FROM` (`db.write`).
- Unquoted ASCII identifiers, an optional schema prefix, case-insensitive keywords, and one optional final semicolon.
- For SELECT, UPDATE and DELETE, optional WHERE comparisons (`=`, `!=`, `<>`, `<`, `<=`, `>`, `>=`) or `IS [NOT] NULL`, combined with AND or OR. Common scalars are `?`, signed decimal numbers, booleans and NULL.

Joins, subqueries, CTEs, calls, string literals, comments, multiple statements and unrecognized tails are outside this subset. A match is syntactic evidence, not SQL validation or proof of runtime behavior. Neither parser consults a schema, resolves views or triggers, or checks bound parameters.

## Known differences

Rust additionally recognizes `$1`, `:name`, `%s`, `%(name)s` and `?1` placeholders, and INSERT without a column list. Rust checks column/value counts when columns are present; Java can accept mismatches. Whitespace rules also differ: for example, Java requires a literal space immediately after WHERE for SELECT and DELETE, while Rust allows a newline. Java throws `IllegalArgumentException` for unsupported SQL; the comparison maps that to `db.unknown` without a table.

## Checking the corpus

Run `cargo test --offline --test sql_parity` for Rust only. With dependencies cached, a JDK 21 on PATH or in `JAVA_HOME`, and the Java integration JAR already built, run:

```sh
python3 scripts/test-sql-parity.py
```

Use `--jar PATH` to select another build. The script runs the Rust test and launches a Java source driver against the actual JAR. Both consume `tests/data/sql_vectors.json`: `rust` is the expected operation/table pair for both unless a `java` override explicitly records a difference. This checks the listed examples, not equivalence across SQL dialects or every accepted input. Rebuild the JAR after changing Java sources.
