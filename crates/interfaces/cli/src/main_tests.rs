#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_types,
    reason = "测试使用临时配置文件验证迁移边界和文件权限。"
)]

use super::{configure_gui_data_directories, migrate_legacy_runtime_env};
use std::path::Path;
use tempfile::TempDir;

struct RestoreGuiStorageEnvironment {
    database_url: Option<std::ffi::OsString>,
    fresh_db: Option<std::ffi::OsString>,
    model_dir: Option<std::ffi::OsString>,
    runtime_dir: Option<std::ffi::OsString>,
    log_dir: Option<std::ffi::OsString>,
}

impl RestoreGuiStorageEnvironment {
    fn capture() -> Self {
        Self {
            database_url: std::env::var_os("BURNCLOUD_DATABASE_URL"),
            fresh_db: std::env::var_os("BURNCLOUD_FRESH_DB"),
            model_dir: std::env::var_os("BURNCLOUD_MODEL_DATA_DIR"),
            runtime_dir: std::env::var_os("BURNCLOUD_RUNTIME_CACHE_DIR"),
            log_dir: std::env::var_os("LOG_DIR"),
        }
    }
}

impl Drop for RestoreGuiStorageEnvironment {
    fn drop(&mut self) {
        for (name, value) in [
            ("BURNCLOUD_DATABASE_URL", self.database_url.as_ref()),
            ("BURNCLOUD_FRESH_DB", self.fresh_db.as_ref()),
            ("BURNCLOUD_MODEL_DATA_DIR", self.model_dir.as_ref()),
            ("BURNCLOUD_RUNTIME_CACHE_DIR", self.runtime_dir.as_ref()),
            ("LOG_DIR", self.log_dir.as_ref()),
        ] {
            if let Some(value) = value {
                std::env::set_var(name, value);
            } else {
                std::env::remove_var(name);
            }
        }
    }
}

#[test]
fn legacy_env_migration_copies_only_burncloud_runtime_secrets_and_keeps_source() {
    let directory = TempDir::new().expect("create isolated config directory");
    let legacy = directory.path().join("legacy.env");
    let destination = directory.path().join("BurnCloud/.env");
    std::fs::create_dir_all(destination.parent().expect("destination parent"))
        .expect("create destination directory");
    std::fs::write(
        &legacy,
        "MASTER_KEY=test-master\nJWT_SECRET=test-jwt\nBURNCLOUD_INTERNAL_SECRET=test-internal\nOTHER_API_KEY=must-not-copy\n",
    )
    .expect("write source config");

    migrate_legacy_runtime_env(&legacy, &destination).expect("migrate selected runtime secrets");

    let migrated = std::fs::read_to_string(&destination).expect("read migrated config");
    assert!(migrated.contains("MASTER_KEY=test-master"));
    assert!(migrated.contains("JWT_SECRET=test-jwt"));
    assert!(migrated.contains("BURNCLOUD_INTERNAL_SECRET=test-internal"));
    assert!(!migrated.contains("OTHER_API_KEY"));
    assert!(legacy.is_file(), "legacy config is retained");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&legacy)
                .expect("read legacy config metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let mode = std::fs::metadata(&destination)
            .expect("read config metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[test]
fn legacy_env_migration_never_overwrites_existing_app_config() {
    let directory = TempDir::new().expect("create isolated config directory");
    let legacy = directory.path().join("legacy.env");
    let destination = directory.path().join("BurnCloud/.env");
    std::fs::create_dir_all(destination.parent().expect("destination parent"))
        .expect("create destination directory");
    std::fs::write(&legacy, "MASTER_KEY=legacy-value\n").expect("write source config");
    std::fs::write(&destination, "MASTER_KEY=current-value\n").expect("write destination config");

    migrate_legacy_runtime_env(&legacy, &destination)
        .expect("existing app config is authoritative");

    assert_eq!(
        std::fs::read_to_string(&destination).expect("read destination config"),
        "MASTER_KEY=current-value\n"
    );
}

#[test]
fn absent_legacy_env_does_not_create_configuration() {
    let directory = TempDir::new().expect("create isolated config directory");
    let legacy = directory.path().join("missing.env");
    let destination = directory.path().join("BurnCloud/.env");
    std::fs::create_dir_all(destination.parent().expect("destination parent"))
        .expect("create destination directory");

    migrate_legacy_runtime_env(Path::new(&legacy), &destination)
        .expect("missing legacy configuration is a no-op");

    assert!(!destination.exists());
}

#[test]
fn normal_gui_storage_uses_only_the_burncloud_user_data_root() {
    let _restore = RestoreGuiStorageEnvironment::capture();
    let directory = TempDir::new().expect("create isolated GUI data root");
    std::env::set_var(
        "BURNCLOUD_DATABASE_URL",
        "sqlite:///tmp/test-only.db?mode=rwc",
    );
    std::env::set_var("BURNCLOUD_FRESH_DB", "1");
    std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", "/tmp/test-models");
    std::env::set_var("BURNCLOUD_RUNTIME_CACHE_DIR", "/tmp/test-runtimes");
    std::env::set_var("LOG_DIR", "/tmp/test-logs");

    configure_gui_data_directories(directory.path()).expect("configure standard GUI data root");

    assert!(std::env::var_os("BURNCLOUD_DATABASE_URL").is_none());
    assert!(std::env::var_os("BURNCLOUD_FRESH_DB").is_none());
    assert_eq!(
        std::env::var_os("BURNCLOUD_MODEL_DATA_DIR").map(std::path::PathBuf::from),
        Some(directory.path().join("models"))
    );
    assert_eq!(
        std::env::var_os("BURNCLOUD_RUNTIME_CACHE_DIR").map(std::path::PathBuf::from),
        Some(directory.path().join("runtimes"))
    );
    assert_eq!(
        std::env::var_os("LOG_DIR").map(std::path::PathBuf::from),
        Some(directory.path().join("logs"))
    );
    assert!(directory.path().join("logs").is_dir());
    assert!(directory.path().join("models").is_dir());
    assert!(directory.path().join("runtimes").is_dir());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(directory.path())
                .expect("root metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
}
