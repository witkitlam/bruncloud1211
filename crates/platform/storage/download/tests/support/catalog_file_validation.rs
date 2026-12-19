#![allow(
    clippy::expect_used,
    reason = "测试断言需要在数据库或隔离目录初始化失败时立即给出明确原因。"
)]

use super::{catalog_downloads, catalog_downloads_local};
use crate::DownloadTaskStatus;
use std::{error::Error, sync::Arc};

struct RestoreModelDataDirectory(Option<std::ffi::OsString>);

impl Drop for RestoreModelDataDirectory {
    fn drop(&mut self) {
        match self.0.take() {
            Some(value) => std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", value),
            None => std::env::remove_var("BURNCLOUD_MODEL_DATA_DIR"),
        }
    }
}

#[tokio::test]
async fn catalog_requires_model_file_inside_root_with_matching_size_and_digest(
) -> Result<(), Box<dyn Error>> {
    let temporary = tempfile::tempdir()?;
    let models = temporary.path().join("models");
    let model_directory = models.join("hf-mirror/org_model/main");
    tokio::fs::create_dir_all(&model_directory).await?;
    let model_path = model_directory.join("model.gguf");
    tokio::fs::write(&model_path, b"abc").await?;

    let previous = std::env::var_os("BURNCLOUD_MODEL_DATA_DIR");
    let _restore = RestoreModelDataDirectory(previous);
    std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", &models);

    let database_path = temporary.path().join("catalog.db");
    let database_url = burncloud_database::sqlite_url(
        &database_path.to_string_lossy().replace('\\', "/"),
        cfg!(windows),
        true,
    );
    let database = Arc::new(burncloud_database::create_database_with_url(&database_url).await?);
    let digest = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    database
        .execute_query_with_params(
            "INSERT INTO sys_downloads (url, status, download_dir, filename, retry_count, model, \
             source, revision, variant_id, artifact_uri, checksum, actual_sha256, final_path, \
             total_length, completed_length) VALUES \
             ('https://huggingface.co/org/model/resolve/main/model.gguf', 'succeeded', \
             'models/hf-mirror/org_model/main', 'model.gguf', 0, 'org/model', 'hf-mirror', \
             'main', 'model.gguf', \
             'https://huggingface.co/org/model/resolve/main/model.gguf', ?, ?, ?, 3, 3)",
            vec![
                digest.into(),
                digest.into(),
                model_path.to_string_lossy().into_owned(),
            ],
        )
        .await?;

    let downloads =
        catalog_downloads(Arc::clone(&database), "org/model", "hf-mirror", "main").await?;
    assert_eq!(downloads[0].status, DownloadTaskStatus::Succeeded);
    assert_eq!(
        downloads[0].local_path.as_deref(),
        Some(model_path.to_str().expect("模型路径"))
    );

    tokio::fs::write(&model_path, b"abd").await?;
    let downloads =
        catalog_downloads(Arc::clone(&database), "org/model", "hf-mirror", "main").await?;
    assert_eq!(downloads[0].status, DownloadTaskStatus::Failed);
    assert!(downloads[0].local_path.is_none());
    assert!(downloads[0].actual_sha256.is_none());

    tokio::fs::write(&model_path, b"").await?;
    let downloads =
        catalog_downloads(Arc::clone(&database), "org/model", "hf-mirror", "main").await?;
    assert_eq!(downloads[0].status, DownloadTaskStatus::Failed);

    let outside_path = temporary.path().join("outside/model.gguf");
    tokio::fs::create_dir_all(outside_path.parent().expect("外部目录")).await?;
    tokio::fs::write(&outside_path, b"abc").await?;
    database
        .execute_query_with_params(
            "UPDATE sys_downloads SET final_path = ?",
            vec![outside_path.to_string_lossy().into_owned()],
        )
        .await?;
    let downloads = catalog_downloads(database, "org/model", "hf-mirror", "main").await?;
    assert_eq!(downloads[0].status, DownloadTaskStatus::Failed);
    assert!(downloads[0].local_path.is_none());
    Ok(())
}

#[tokio::test]
async fn local_catalog_only_checks_file_metadata() -> Result<(), Box<dyn Error>> {
    let temporary = tempfile::tempdir()?;
    let models = temporary.path().join("models");
    let model_directory = models.join("hf-mirror/org_model/main");
    tokio::fs::create_dir_all(&model_directory).await?;
    let model_path = model_directory.join("model.gguf");
    tokio::fs::write(&model_path, b"abc").await?;

    let previous = std::env::var_os("BURNCLOUD_MODEL_DATA_DIR");
    let _restore = RestoreModelDataDirectory(previous);
    std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", &models);

    let database_path = temporary.path().join("catalog-local.db");
    let database_url = burncloud_database::sqlite_url(
        &database_path.to_string_lossy().replace('\\', "/"),
        cfg!(windows),
        true,
    );
    let database = Arc::new(burncloud_database::create_database_with_url(&database_url).await?);
    let digest = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    database
        .execute_query_with_params(
            "INSERT INTO sys_downloads (url, status, download_dir, filename, retry_count, model, \
             source, revision, variant_id, artifact_uri, checksum, actual_sha256, final_path, \
             total_length, completed_length) VALUES \
             ('https://huggingface.co/org/model/resolve/main/model.gguf', 'succeeded', \
             'models/hf-mirror/org_model/main', 'model.gguf', 0, 'org/model', 'hf-mirror', \
             'main', 'model.gguf', \
             'https://huggingface.co/org/model/resolve/main/model.gguf', ?, ?, ?, 3, 3)",
            vec![
                digest.into(),
                digest.into(),
                model_path.to_string_lossy().into_owned(),
            ],
        )
        .await?;

    let downloads =
        catalog_downloads_local(Arc::clone(&database), "org/model", "hf-mirror", "main").await?;
    assert_eq!(downloads[0].status, DownloadTaskStatus::Succeeded);

    tokio::fs::write(&model_path, b"").await?;
    let downloads = catalog_downloads_local(database, "org/model", "hf-mirror", "main").await?;
    assert_eq!(downloads[0].status, DownloadTaskStatus::Failed);
    Ok(())
}
