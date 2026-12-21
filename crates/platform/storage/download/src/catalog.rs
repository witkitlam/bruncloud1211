//! 查询模型下载记录，并登记经完整校验的已有模型文件；不启动下载执行器。

use crate::{DownloadError, DownloadTaskStatus};
use burncloud_database::Database;
use burncloud_database_sys::DownloadDB;
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Arc};
use tokio::io::AsyncReadExt;

/// 查找下载器预期位置已有的普通文件，并兼容旧版仓库名文件；不接受符号链接。
///
/// # Examples
/// ```no_run
/// # async fn example() -> Result<(), burncloud_download::DownloadError> {
/// let path = burncloud_download::existing_download_file(
///     "https://example.invalid/org/model/resolve/main/model.gguf", "models/org/model"
/// ).await?;
/// # let _ = path; Ok(()) }
/// ```
/// # Notes
/// 返回路径不代表文件可信，调用方必须使用可信预期摘要完整校验。新下载使用 URL
/// 中的工件文件名；旧版模型以仓库名保存时，仅在同一身份目录下作为恢复候选。
pub async fn existing_download_file(
    url: &str,
    dir: &str,
) -> Result<Option<std::path::PathBuf>, DownloadError> {
    Ok(existing_download_files(url, dir).await?.into_iter().next())
}

async fn existing_download_files(
    url: &str,
    dir: &str,
) -> Result<Vec<std::path::PathBuf>, DownloadError> {
    let mut filenames = vec![crate::utils::extract_filename_from_url(url)
        .as_deref()
        .map(crate::utils::sanitize_filename)
        .transpose()?
        .ok_or(DownloadError::InvalidFilename)?];
    if let Some(legacy) = crate::utils::extract_legacy_repository_filename_from_url(url) {
        let legacy = crate::utils::sanitize_filename(&legacy)?;
        if !filenames.contains(&legacy) {
            filenames.push(legacy);
        }
    }
    let directory = crate::utils::normalize_download_dir(dir).await?;
    let mut paths = Vec::with_capacity(filenames.len());
    for filename in filenames {
        let path = directory.join(filename);
        match tokio::fs::symlink_metadata(&path).await {
            Ok(metadata) if metadata.file_type().is_file() => paths.push(path),
            Ok(_) => {
                return Err(DownloadError::InvalidDirectory(
                    "模型目标不是普通文件".into(),
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(paths)
}

/// 完整校验已有文件并登记模型身份；不移动、覆盖或删除原文件。
///
/// # Examples
/// ```no_run
/// # async fn example(db: std::sync::Arc<burncloud_database::Database>) -> Result<(), burncloud_download::DownloadError> {
/// let _ = burncloud_download::recover_existing_task(db, "org/model", "hf-mirror", "main", "model.gguf", "https://example.invalid/org/model/resolve/main/model.gguf", "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "models/org/model").await?;
/// # Ok(()) }
/// ```
/// # Notes
/// 预期摘要必须来自可信模型目录；不匹配时返回空结果，原文件保持不变。
#[expect(clippy::too_many_arguments, reason = "模型身份需要逐项验证和登记")]
pub async fn recover_existing_task(
    database: Arc<Database>,
    model: &str,
    source: &str,
    revision: &str,
    variant: &str,
    uri: &str,
    checksum: &str,
    directory: &str,
) -> Result<Option<i64>, DownloadError> {
    if [model, source, revision, variant, uri]
        .iter()
        .any(|value| value.trim().is_empty())
        || !checksum.strip_prefix("sha256:").is_some_and(|digest| {
            digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err(DownloadError::InvalidRecord("模型身份或摘要无效".into()));
    }
    let candidates = existing_download_files(uri, directory).await?;
    let mut verified_file = None;
    for path in candidates {
        let mut file = tokio::fs::File::open(&path).await?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        if format!("sha256:{:x}", hasher.finalize()) == checksum {
            let size = i64::try_from(file.metadata().await?.len())
                .map_err(|_| DownloadError::InvalidRecord("模型文件过大".into()))?;
            verified_file = Some((path, size));
            break;
        }
    }
    let Some((path, size)) = verified_file else {
        return Ok(None);
    };
    let parent = path
        .parent()
        .ok_or_else(|| DownloadError::InvalidDirectory("模型目录无效".into()))?;
    let filename = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or(DownloadError::InvalidFilename)?;
    let store = DownloadDB::new_shared_db(database).await?;
    let task_id = store
        .insert_task(uri, &parent.to_string_lossy(), filename)
        .await?;
    store
        .set_identity(task_id, model, source, revision, variant, uri, checksum)
        .await?;
    store
        .update_task_progress(task_id, "downloading", (size, size, 0))
        .await?;
    store
        .mark_completed(task_id, &path.to_string_lossy(), size, size, true)
        .await?;
    store.mark_verified(task_id, checksum).await?;
    Ok(Some(task_id))
}

/// 一条完整变体身份的最新任务凭据；只有验证成功才返回路径和摘要。
#[derive(Debug)]
pub struct CatalogDownload {
    /// 数据库内稳定的下载任务 ID；用于区分当前进程任务与重启后遗留状态。
    pub task_id: i64,
    /// 真实仓库的文件名（含子目录）。
    pub variant_id: String,
    /// 下载请求的原始工件地址。
    pub artifact_uri: String,
    /// 下载请求固定的 SHA-256。
    pub checksum: String,
    /// 已知的文件长度；离线重建目录时使用。
    pub total_bytes: u64,
    /// 文件与校验记录共同决定的本地状态。
    pub status: DownloadTaskStatus,
    /// 已校验文件的本机路径。
    pub local_path: Option<String>,
    /// 已校验文件的实际摘要。
    pub actual_sha256: Option<String>,
}

/// 按完整工件身份查找成功的下载记录；调用方仍须重新校验文件摘要。
///
/// # Examples
/// ```no_run
/// # async fn example(db: std::sync::Arc<burncloud_database::Database>) -> Result<(), burncloud_download::DownloadError> {
/// let id = burncloud_download::find_verified_task(db, "org/model", "huggingface", "main", "model.gguf", "https://example.invalid/model.gguf", "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").await?;
/// # let _ = id; Ok(()) }
/// ```
/// # Notes
/// 只返回身份、登记摘要与磁盘文件均存在的任务，不依赖当前下载目录。
#[expect(clippy::too_many_arguments, reason = "工件身份必须逐项精确匹配")]
pub async fn find_verified_task(
    database: Arc<Database>,
    model: &str,
    source: &str,
    revision: &str,
    variant_id: &str,
    uri: &str,
    checksum: &str,
) -> Result<Option<i64>, DownloadError> {
    let store = DownloadDB::new_shared_db(database).await?;
    let Some(row) = store
        .find_model_artifact(model, source, revision, variant_id, uri, checksum)
        .await?
    else {
        return Ok(None);
    };
    if row.status != "succeeded" || row.actual_sha256.as_deref() != Some(checksum) {
        return Ok(None);
    }
    let Some(path) = row.final_path.as_deref() else {
        return Ok(None);
    };
    let Some(path) = crate::utils::existing_database_file(path).await? else {
        return Ok(None);
    };
    if !Box::pin(verify_local_artifact_file(
        &path,
        row.total_length,
        checksum,
    ))
    .await?
    {
        return Ok(None);
    }
    Ok(Some(row.id))
}

async fn verify_local_artifact_file(
    path: &Path,
    expected_bytes: Option<i64>,
    checksum: &str,
) -> Result<bool, DownloadError> {
    let Some(expected_bytes) = expected_bytes.filter(|size| *size > 0) else {
        return Ok(false);
    };
    let Some(expected_digest) = checksum.strip_prefix("sha256:") else {
        return Ok(false);
    };
    if expected_digest.len() != 64 || !expected_digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Ok(false);
    }

    let metadata = tokio::fs::metadata(path).await?;
    if !metadata.is_file() || metadata.len() != expected_bytes as u64 {
        return Ok(false);
    }

    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    let actual = format!("sha256:{:x}", hasher.finalize());
    Ok(actual.eq_ignore_ascii_case(checksum))
}

/// 读取指定仓库修订的本地下载快照，按任务 ID 降序返回。
///
/// # Examples
/// ```no_run
/// # async fn example(db: std::sync::Arc<burncloud_database::Database>) -> Result<(), burncloud_download::DownloadError> {
/// let records = burncloud_download::catalog_downloads(db, "org/model", "modelscope", "master").await?;
/// # Ok(()) }
/// ```
/// # Notes
/// 即使仓库和修订相同，调用方仍须同时匹配变体、URI 和期望摘要。
pub async fn catalog_downloads(
    database: Arc<Database>,
    model: &str,
    source: &str,
    revision: &str,
) -> Result<Vec<CatalogDownload>, DownloadError> {
    Box::pin(catalog_downloads_internal(
        database, model, source, revision, true,
    ))
    .await
}

/// 读取模型选择页需要的本机下载快照。
///
/// # Examples
/// ```no_run
/// # async fn example(db: std::sync::Arc<burncloud_database::Database>) -> Result<(), burncloud_download::DownloadError> {
/// let records = burncloud_download::catalog_downloads_local(db, "org/model", "modelscope", "master").await?;
/// # Ok(()) }
/// ```
///
/// # Notes
/// 该接口只做数据库身份、普通文件和文件大小核对，不在模型选择页重复读取整个大文件。
/// 模型真正启动或恢复前仍由部署流程执行完整 SHA-256 校验。
pub async fn catalog_downloads_local(
    database: Arc<Database>,
    model: &str,
    source: &str,
    revision: &str,
) -> Result<Vec<CatalogDownload>, DownloadError> {
    Box::pin(catalog_downloads_internal(
        database, model, source, revision, false,
    ))
    .await
}

#[expect(
    clippy::cognitive_complexity,
    reason = "目录过滤必须同时核对任务状态、身份凭据和磁盘文件"
)]
async fn catalog_downloads_internal(
    database: Arc<Database>,
    model: &str,
    source: &str,
    revision: &str,
    verify_digest: bool,
) -> Result<Vec<CatalogDownload>, DownloadError> {
    let store = DownloadDB::new_shared_db(database).await?;
    let records = store.model_downloads(model, source, revision).await?;
    let mut downloads = Vec::new();
    for row in records {
        let (Some(variant_id), Some(artifact_uri), Some(checksum)) =
            (row.variant_id, row.artifact_uri, row.checksum)
        else {
            continue;
        };
        let mut status = crate::operations::status_from_record(&row.status)
            .unwrap_or(DownloadTaskStatus::Failed);
        let mut local_path = None;
        let mut actual_sha256 = None;
        if status == DownloadTaskStatus::Succeeded {
            let digest_valid = checksum
                .strip_prefix("sha256:")
                .is_some_and(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
                && row.actual_sha256.as_ref() == Some(&checksum);
            let is_verified_file = match row.final_path.as_deref() {
                Some(path) if digest_valid => {
                    match crate::utils::existing_database_file(path).await {
                        Ok(Some(path)) => {
                            let result = if verify_digest {
                                Box::pin(verify_local_artifact_file(
                                    &path,
                                    row.total_length,
                                    &checksum,
                                ))
                                .await
                            } else {
                                verify_local_artifact_metadata(&path, row.total_length).await
                            };
                            match result {
                                Ok(valid) => valid,
                                Err(error) => {
                                    tracing::warn!(%error, "已登记的模型文件无法核对");
                                    false
                                }
                            }
                        }
                        Ok(None) => false,
                        Err(error) => {
                            tracing::warn!(%error, "已登记的模型文件不可读");
                            false
                        }
                    }
                }
                _ => false,
            };
            if is_verified_file {
                local_path = row.final_path;
                actual_sha256 = row.actual_sha256;
            } else {
                status = DownloadTaskStatus::Failed;
            }
        }
        downloads.push(CatalogDownload {
            task_id: row.id,
            variant_id,
            artifact_uri,
            checksum,
            total_bytes: row.total_length.unwrap_or_default().max(0) as u64,
            status,
            local_path,
            actual_sha256,
        });
    }
    Ok(downloads)
}

async fn verify_local_artifact_metadata(
    path: &Path,
    expected_bytes: Option<i64>,
) -> Result<bool, DownloadError> {
    let Some(expected_bytes) = expected_bytes.filter(|size| *size > 0) else {
        return Ok(false);
    };
    let metadata = tokio::fs::metadata(path).await?;
    Ok(metadata.is_file() && metadata.len() == expected_bytes as u64)
}

#[cfg(test)]
#[path = "../tests/support/catalog_file_validation.rs"]
mod catalog_file_validation_tests;
