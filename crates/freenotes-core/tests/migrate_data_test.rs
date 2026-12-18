use std::fs;
use std::path::PathBuf;

use freenotes_core::migrate::migrate_legacy_data;

struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "freenotes-rs-{name}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn copies_notes_and_backups_without_moving_the_legacy_directory() {
    let legacy = TempDir::new("legacy");
    let current = TempDir::new("current");
    fs::write(legacy.0.join("notes-data.json"), "{\"version\":1}").unwrap();
    fs::create_dir_all(legacy.0.join("backups")).unwrap();
    fs::write(legacy.0.join("backups").join("notes-2026-01-01.json"), "{}").unwrap();

    let result = migrate_legacy_data(&current.0, &legacy.0).unwrap();

    assert!(result.migrated);
    assert_eq!(
        fs::read_to_string(current.0.join("notes-data.json")).unwrap(),
        "{\"version\":1}"
    );
    assert!(current
        .0
        .join("backups")
        .join("notes-2026-01-01.json")
        .exists());
    assert!(legacy.0.join("notes-data.json").exists());
}

#[test]
fn never_overwrites_an_existing_new_data_file() {
    let legacy = TempDir::new("legacy");
    let current = TempDir::new("current");
    fs::write(legacy.0.join("notes-data.json"), "legacy").unwrap();
    fs::write(current.0.join("notes-data.json"), "current").unwrap();

    assert!(!migrate_legacy_data(&current.0, &legacy.0).unwrap().migrated);
    assert_eq!(
        fs::read_to_string(current.0.join("notes-data.json")).unwrap(),
        "current"
    );
}
