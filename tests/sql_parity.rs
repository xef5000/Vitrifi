use serde::Deserialize;
use vitrifi::effects::classify_sql;

#[derive(Deserialize)]
struct Vector {
    sql: String,
    rust: (String, Option<String>),
}

#[test]
fn classify_shared_sql_vectors() {
    let cases: Vec<Vector> = serde_json::from_str(include_str!("data/sql_vectors.json")).unwrap();
    assert!(!cases.is_empty());
    for (index, case) in cases.iter().enumerate() {
        assert_eq!(
            classify_sql(&case.sql),
            case.rust,
            "SQL vector {}",
            index + 1
        );
    }
}
