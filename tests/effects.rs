use vitrifi::effects::analyze;

#[test]
fn prepared_statements_use_normalized_table_and_call_line() {
    let cases = [
        ("python", "# cursor.execute('DELETE FROM wrong')\ncursor.execute(\n  'SELECT id, name FROM App.Users WHERE id = %s AND disabled IS NOT NULL;', args)", "cursor.execute", "db.read"),
        ("typescript", "const fake = 'db.query(sql)';\nawait pool.query<User>(`UPDATE app.users SET id=$1, active=true WHERE id <> $2`, args);", "pool.query", "db.write"),
        ("javascript", "// db.query(sql)\ndb.execute('INSERT INTO app.users (id, name) VALUES (?, ?)');", "db.execute", "db.write"),
        ("go", "package main\nfunc f() { db.ExecContext(ctx, `DELETE FROM app.users WHERE id = $1`, id) }", "db.ExecContext", "db.write"),
        ("rust", "fn f() {\nsqlx::query!(r#\"SELECT * FROM App.Users\"#); }", "sqlx::query!", "db.read"),
    ];
    for (lang, source, call, op) in cases {
        let effects = analyze(lang, source);
        assert_eq!(effects.len(), 1, "{lang}: {effects:?}");
        let effect = &effects[0];
        assert_eq!(effect.line, 2);
        assert_eq!(effect.call, call);
        assert_eq!(effect.operation, op, "{lang}");
        assert_eq!(effect.resource.as_deref(), Some("app.users"));
    }
}

#[test]
fn unsupported_sql_is_never_a_partial_read_or_payload() {
    for sql in [
        "SELECT * FROM users; DELETE FROM private_table",
        "SELECT * FROM users JOIN roles ON users.id=roles.id",
        "SELECT mutating_fn() FROM users",
        "SELECT * FROM users WHERE id IN (SELECT id FROM roles)",
        "SELECT * FROM users -- comment",
        "SELECT * FROM users WHERE name='sensitive'",
        "UPDATE users SET name=fn(?)",
        "INSERT INTO users(id) VALUES (?,?)",
        "WITH users AS (DELETE FROM users) SELECT * FROM users",
    ] {
        let source = format!("db.execute(\"{sql}\")");
        let effects = analyze("python", &source);
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].operation, "db.unknown", "{sql}");
        assert_eq!(effects[0].resource, None);
        assert_eq!(effects[0].call, "db.execute");
    }
}

#[test]
fn dynamic_queries_remain_unknown() {
    for (lang, source) in [
        ("python", "cur.execute(f'SELECT * FROM {table}')"),
        ("typescript", "pool.query(`SELECT * FROM ${table}`)"),
        ("javascript", "db.query('SELECT * FROM users' + suffix)"),
        ("go", "package main\nfunc f() { db.Query(query) }"),
        ("rust", "fn f() { conn.execute(sql, args); }"),
    ] {
        let effects = analyze(lang, source);
        assert_eq!(effects.len(), 1, "{lang}");
        assert_eq!(effects[0].operation, "db.unknown", "{lang}");
        assert_eq!(effects[0].resource, None);
    }
}

#[test]
fn library_calls_do_not_match_comments_strings_or_arbitrary_getters() {
    for (lang, source, op, resource) in [
        (
            "python",
            "# requests.post('ignored')\nobj.get('key')\nopen('out','w')",
            "fs.write",
            Some("out"),
        ),
        (
            "typescript",
            "const s = `fetch('ignored')`; fetch(url);",
            "http.request",
            None,
        ),
        (
            "javascript",
            "fs.promises.readFile('data')",
            "fs.read",
            Some("data"),
        ),
        (
            "go",
            "package main\nfunc f() { http.Get(\"https://example.org\") }",
            "http.request",
            Some("https://example.org"),
        ),
        (
            "rust",
            "fn f() { std::fs::write(\"out\", data); }",
            "fs.write",
            Some("out"),
        ),
    ] {
        let effects = analyze(lang, source);
        assert_eq!(effects.len(), 1, "{lang}: {effects:?}");
        assert_eq!(effects[0].operation, op);
        assert_eq!(effects[0].resource.as_deref(), resource);
    }
}

#[test]
fn library_evidence_distinguishes_dynamic_modes_and_omits_arguments() {
    let effects = analyze(
        "python",
        r#"
open("input")
open("output", mode="wb")
open(path, mode)
requests.get("https://example.org/orders?token=hidden")
subprocess.run(["program", "hidden"])
producer.send("orders", "hidden")
"#,
    );
    let observed: Vec<_> = effects
        .iter()
        .map(|e| (e.operation.as_str(), e.resource.as_deref()))
        .collect();
    assert_eq!(
        observed,
        [
            ("fs.read", Some("input")),
            ("fs.write", Some("output")),
            ("fs.unknown", None),
            ("http.request", Some("https://example.org/orders")),
            ("process.spawn", None),
            ("message.publish", Some("orders")),
        ]
    );
}
