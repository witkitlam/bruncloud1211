#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_types,
    reason = "数据库迁移测试使用临时 SQLite 文件和断言直接验证备份结果。"
)]
use super::{create_database_with_url, sqlite_url, Database};
use crate::get_default_database_path;
use std::path::Path;
use tempfile::TempDir;

fn sqlite_file_url(path: &Path) -> String {
    sqlite_url(&path.to_string_lossy(), cfg!(windows), true)
}

#[test]
fn default_database_uses_the_platform_standard_burncloud_data_directory() {
    let expected = dirs::data_local_dir()
        .expect("platform local data directory")
        .join("BurnCloud")
        .join("data.db");
    assert_eq!(
        get_default_database_path().expect("default database path"),
        expected
    );
}

async fn open_database(path: &Path) -> Database {
    create_database_with_url(&sqlite_file_url(path))
        .await
        .expect("open isolated test database")
}

#[tokio::test]
async fn legacy_backup_copies_a_consistent_wal_database_and_keeps_the_source() {
    let root = TempDir::new().expect("create test directory");
    let source_path = root.path().join(".burncloud/data.db");
    std::fs::create_dir_all(source_path.parent().expect("source parent"))
        .expect("create legacy directory");
    let destination_path = root.path().join("Application Support/BurnCloud/data.db");
    let source = open_database(&source_path).await;
    source
        .execute_query("PRAGMA journal_mode=WAL")
        .await
        .expect("enable WAL on the isolated legacy database");
    source
        .execute_query("CREATE TABLE migration_probe (value TEXT NOT NULL)")
        .await
        .expect("create migration probe table");
    source
        .execute_query("INSERT INTO migration_probe (value) VALUES ('wal-preserved')")
        .await
        .expect("write source row");

    super::migrate_database_if_missing(&source_path, &destination_path)
        .await
        .expect("backup legacy database");

    assert!(source_path.is_file(), "legacy source remains available");
    assert!(destination_path.is_file(), "new destination was created");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&destination_path)
                .expect("read migrated database metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(destination_path.parent().expect("destination parent"))
                .expect("read data directory metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(source_path.parent().expect("source parent"))
                .expect("read legacy directory metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&source_path)
                .expect("read legacy database metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    let migrated = open_database(&destination_path).await;
    let (value,): (String,) = migrated
        .fetch_one("SELECT value FROM migration_probe")
        .await
        .expect("read migrated row");
    assert_eq!(value, "wal-preserved");
    migrated.close().await.expect("close migrated database");
    source.close().await.expect("close source database");
}

#[tokio::test]
async fn legacy_backup_never_replaces_an_existing_destination() {
    let root = TempDir::new().expect("create test directory");
    let source_path = root.path().join(".burncloud/data.db");
    let destination_path = root.path().join("Application Support/BurnCloud/data.db");
    std::fs::create_dir_all(source_path.parent().expect("source parent"))
        .expect("create legacy directory");
    std::fs::create_dir_all(destination_path.parent().expect("destination parent"))
        .expect("create destination directory");
    let source = open_database(&source_path).await;
    source
        .execute_query("CREATE TABLE migration_probe (value TEXT NOT NULL)")
        .await
        .expect("create source table");
    source
        .execute_query("INSERT INTO migration_probe (value) VALUES ('legacy')")
        .await
        .expect("insert source row");
    let destination = open_database(&destination_path).await;
    destination
        .execute_query("CREATE TABLE destination_probe (value TEXT NOT NULL)")
        .await
        .expect("create destination table");
    destination
        .execute_query("INSERT INTO destination_probe (value) VALUES ('existing')")
        .await
        .expect("insert destination row");

    super::migrate_database_if_missing(&source_path, &destination_path)
        .await
        .expect("existing destination is left untouched");

    let (value,): (String,) = destination
        .fetch_one("SELECT value FROM destination_probe")
        .await
        .expect("read existing destination row");
    assert_eq!(value, "existing");
    let (source_value,): (String,) = source
        .fetch_one("SELECT value FROM migration_probe")
        .await
        .expect("read source row");
    assert_eq!(source_value, "legacy");
    destination.close().await.expect("close destination");
    source.close().await.expect("close source");
}

#[tokio::test]
async fn missing_legacy_database_is_a_noop() {
    let root = TempDir::new().expect("create test directory");
    let source_path = root.path().join("missing/data.db");
    let destination_path = root.path().join("BurnCloud/data.db");

    super::migrate_database_if_missing(&source_path, &destination_path)
        .await
        .expect("missing source is not a migration error");

    assert!(!destination_path.exists());
}
#[tokio::test]
async fn failed_legacy_backup_never_publishes_a_partial_destination() {
    let root = TempDir::new().expect("create test directory");
    let source_path = root.path().join(".burncloud/data.db");
    let destination_path = root.path().join("Application Support/BurnCloud/data.db");
    std::fs::create_dir_all(source_path.parent().expect("source parent"))
        .expect("create legacy directory");
    std::fs::write(&source_path, b"not a SQLite database").expect("write corrupt source");

    let result = super::migrate_database_if_missing(&source_path, &destination_path).await;

    assert!(result.is_err());
    assert!(
        source_path.is_file(),
        "corrupt source is retained for recovery"
    );
    assert!(
        !destination_path.exists(),
        "failed backup is never published"
    );
    assert!(
        std::fs::read_dir(destination_path.parent().expect("destination parent"))
            .expect("read destination directory")
            .next()
            .is_none(),
        "temporary migration files are cleaned after failure"
    );
}
