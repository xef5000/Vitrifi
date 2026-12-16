use std::{fs, path::Path};

// A developer's local verification record must not affect graph fixtures.
pub fn checkout() -> tempfile::TempDir {
    let fixture = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/checkout");
    for file in vitrifi::compiler::repository_files(&source).unwrap() {
        let destination = fixture.path().join(&file);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::copy(source.join(file), destination).unwrap();
    }
    fixture
}
