use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use deadpool_sqlite::Pool;
use rusqlite::{Connection, OpenFlags};

use crate::error::{Result, StorageError};
use crate::migrations::{latest_schema_version, run_migrations};

pub const MAX_BACKUP_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB
pub const SQLITE_HEADER_MAGIC: &[u8; 16] = b"SQLite format 3\0";

static BACKUP_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedBackupInfo {
    pub original_schema_version: u32,
    pub migrated_schema_version: u32,
    pub user_count: usize,
    pub admin_count: usize,
    pub library_count: usize,
    pub media_item_count: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupValidationError {
    #[error("Backup file is missing or empty")]
    EmptyOrMissing,
    #[error("Backup file exceeds maximum supported size of 512 MiB")]
    TooLarge,
    #[error("File is not a valid SQLite 3 database")]
    NotSqlite,
    #[error("Backup was created by a newer version of Kadr (schema v{backup_version} > supported v{supported_version})")]
    NewerSchema {
        backup_version: u32,
        supported_version: u32,
    },
    #[error("Database file is not a Kadr catalog database")]
    NotKadrDatabase,
    #[error("SQLite integrity check failed: {0}")]
    CorruptDatabase(String),
    #[error(
        "Backup contains no administrator user account; restoring would lock out administration"
    )]
    NoAdminUser,
    #[error("I/O error reading backup: {0}")]
    Io(#[from] std::io::Error),
}

fn ensure_secure_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn set_owner_only_file_permissions(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Creates an online, defragmented standalone SQLite snapshot at `target_path` via `VACUUM INTO`.
pub async fn vacuum_into_file(pool: &Pool, target_path: &Path) -> Result<u64> {
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    ensure_secure_dir(parent)
        .map_err(|e| StorageError::InvalidInput(format!("Failed to prepare backup dir: {e}")))?;

    let seq = BACKUP_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".tmp-backup-{}-{seq}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp_path);

    let tmp_for_sql = tmp_path.to_string_lossy().into_owned();
    let conn = pool.get().await?;
    let vacuum_res = conn
        .interact(move |c| c.execute("VACUUM INTO ?1", [tmp_for_sql]))
        .await?;

    if let Err(err) = vacuum_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StorageError::Database(err));
    }

    if let Err(e) = set_owner_only_file_permissions(&tmp_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StorageError::InvalidInput(format!(
            "Failed to set 0600 permissions on backup snapshot: {e}"
        )));
    }

    if let Err(e) = std::fs::rename(&tmp_path, target_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StorageError::InvalidInput(format!(
            "Failed to finalize backup file: {e}"
        )));
    }

    let size = std::fs::metadata(target_path)
        .map(|m| m.len())
        .map_err(|e| StorageError::InvalidInput(format!("Failed to stat backup file: {e}")))?;
    Ok(size)
}

/// Validates a staged SQLite backup file in isolation and upgrades older Kadr schemas to latest.
///
/// NOTE: Mutates `staged_path` in place when applying forward migrations, so callers MUST pass a
/// temporary staged copy rather than a user's stored vault file.
pub fn validate_and_prepare_restore_db(
    staged_path: &Path,
) -> std::result::Result<ValidatedBackupInfo, BackupValidationError> {
    let meta = match std::fs::metadata(staged_path) {
        Ok(m) if m.is_file() && m.len() >= 100 => m,
        Ok(m) if m.len() == 0 => return Err(BackupValidationError::EmptyOrMissing),
        Ok(_) => return Err(BackupValidationError::NotSqlite),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(BackupValidationError::EmptyOrMissing)
        }
        Err(e) => return Err(BackupValidationError::Io(e)),
    };

    if meta.len() > MAX_BACKUP_BYTES {
        return Err(BackupValidationError::TooLarge);
    }

    let mut header = [0u8; 16];
    {
        let mut f = std::fs::File::open(staged_path)?;
        f.read_exact(&mut header)
            .map_err(|_| BackupValidationError::NotSqlite)?;
    }
    if &header != SQLITE_HEADER_MAGIC {
        return Err(BackupValidationError::NotSqlite);
    }

    let mut conn = Connection::open(staged_path)
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA journal_mode = DELETE;")
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;

    let raw_version: i64 = conn
        .query_row("PRAGMA user_version;", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    if raw_version < 0 {
        return Err(BackupValidationError::CorruptDatabase(
            "Negative SQLite user_version".to_string(),
        ));
    }
    let original_schema_version = raw_version as u32;
    let supported_version = latest_schema_version();
    if original_schema_version > supported_version {
        return Err(BackupValidationError::NewerSchema {
            backup_version: original_schema_version,
            supported_version,
        });
    }

    let integrity: String = conn
        .query_row("PRAGMA integrity_check(1);", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(BackupValidationError::CorruptDatabase(integrity));
    }

    // Verify core Kadr tables already exist BEFORE running migrations so arbitrary non-Kadr
    // SQLite databases (user_version == 0) are rejected cleanly.
    for required_table in ["users", "libraries", "media_items"] {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [required_table],
                |r| r.get(0),
            )
            .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
        if exists == 0 {
            return Err(BackupValidationError::NotKadrDatabase);
        }
    }

    run_migrations(&mut conn).map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;

    let fk_violations: i64 = {
        let mut stmt = conn
            .prepare("PRAGMA foreign_key_check;")
            .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
        let mut count = 0i64;
        while rows
            .next()
            .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?
            .is_some()
        {
            count += 1;
        }
        count
    };
    if fk_violations > 0 {
        return Err(BackupValidationError::CorruptDatabase(format!(
            "{fk_violations} foreign key constraint violation(s)"
        )));
    }

    let migrated_version: i64 = conn
        .query_row("PRAGMA user_version;", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;

    let user_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    let admin_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM users WHERE LOWER(role) = 'admin'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    if admin_count < 1 {
        return Err(BackupValidationError::NoAdminUser);
    }

    let library_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM libraries", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    let media_item_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM media_items", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;

    Ok(ValidatedBackupInfo {
        original_schema_version,
        migrated_schema_version: migrated_version as u32,
        user_count: user_count.max(0) as usize,
        admin_count: admin_count.max(0) as usize,
        library_count: library_count.max(0) as usize,
        media_item_count: media_item_count.max(0) as usize,
    })
}

/// Atomically overwrites the live pooled SQLite database from `validated_source_path` using
/// SQLite's native Online Backup API (`rusqlite::backup::Backup`), preserving pooled connections.
pub async fn restore_database_online(pool: &Pool, validated_source_path: &Path) -> Result<()> {
    let source_path = validated_source_path.to_path_buf();
    let dst_conn = pool.get().await?;
    dst_conn
        .interact(move |dst| -> rusqlite::Result<()> {
            let src = Connection::open_with_flags(&source_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            src.execute_batch("PRAGMA busy_timeout = 5000;")?;
            dst.execute_batch("PRAGMA foreign_keys = OFF;")?;
            let copy_res = (|| -> rusqlite::Result<()> {
                let backup = rusqlite::backup::Backup::new(&src, dst)?;
                backup.run_to_completion(256, Duration::from_millis(5), None)
            })();
            let _ = dst.execute_batch("PRAGMA foreign_keys = ON;");
            copy_res?;
            let _ = dst.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            Ok(())
        })
        .await??;
    Ok(())
}
