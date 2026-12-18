//! Legacy MacNotes data migration mirroring `src/main/migrateData.ts`.

use std::path::{Path, PathBuf};

pub struct MigrationResult {
    pub migrated: bool,
    pub source: Option<PathBuf>,
}

const DATA_FILE: &str = "notes-data.json";

/// Copy the legacy MacNotes data into the new FreeNotes data directory.
/// Copying (rather than moving) keeps the old installation recoverable.
pub fn migrate_legacy_data(
    new_dir: &Path,
    legacy_dir: &Path,
) -> Result<MigrationResult, std::io::Error> {
    let new_abs = std::path::absolute(new_dir).unwrap_or_else(|_| new_dir.to_path_buf());
    let legacy_abs = std::path::absolute(legacy_dir).unwrap_or_else(|_| legacy_dir.to_path_buf());
    if new_abs == legacy_abs {
        return Ok(MigrationResult {
            migrated: false,
            source: None,
        });
    }

    let legacy_data_path = legacy_dir.join(DATA_FILE);
    let new_data_path = new_dir.join(DATA_FILE);
    if !legacy_data_path.exists() || new_data_path.exists() {
        return Ok(MigrationResult {
            migrated: false,
            source: None,
        });
    }

    std::fs::create_dir_all(new_dir)?;
    std::fs::copy(&legacy_data_path, &new_data_path)?;

    let legacy_backup_dir = legacy_dir.join("backups");
    let new_backup_dir = new_dir.join("backups");
    if legacy_backup_dir.exists() {
        std::fs::create_dir_all(&new_backup_dir)?;
        for entry in std::fs::read_dir(&legacy_backup_dir)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !file_type.is_file() || !name_str.ends_with(".json") {
                continue;
            }
            let source = entry.path();
            let target = new_backup_dir.join(&name);
            if !target.exists() {
                std::fs::copy(&source, &target)?;
            }
        }
    }

    Ok(MigrationResult {
        migrated: true,
        source: Some(legacy_dir.to_path_buf()),
    })
}
