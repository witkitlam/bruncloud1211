#![allow(
    clippy::panic_in_result_fn,
    reason = "测试断言用于在首个不变量失败时终止用例"
)]

use std::error::Error;
use std::sync::Arc;
use url::Url;

struct RestoreModelDataDirectory(Option<std::ffi::OsString>);

impl Drop for RestoreModelDataDirectory {
    fn drop(&mut self) {
        match self.0.take() {
            Some(value) => std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", value),
            None => std::env::remove_var("BURNCLOUD_MODEL_DATA_DIR"),
        }
    }
}

fn test_manager(
    db: burncloud_database_sys::DownloadDB,
) -> Result<super::DownloadManager, Box<dyn Error>> {
    let endpoint = Url::parse("http://127.0.0.1:1/jsonrpc")?;
    let executor = crate::executor::ExecutorRuntime::new_for_test(endpoint)?;
    Ok(super::DownloadManager {
        executor: Arc::new(executor),
        db: Arc::new(db),
        task_states: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        start_lock: tokio::sync::Mutex::new(()),
        task_lock: Arc::new(tokio::sync::Mutex::new(())),
        cancellation: Default::default(),
        monitor: tokio::sync::Mutex::new(None),
    })
}

#[tokio::test]
async fn persisted_progress_and_verified_file_are_reused_without_executor(
) -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let model_root = temp.path().join("models");
    tokio::fs::create_dir_all(&model_root).await?;
    let previous = std::env::var_os("BURNCLOUD_MODEL_DATA_DIR");
    let _restore = RestoreModelDataDirectory(previous);
    std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", &model_root);
    let directory = model_root.canonicalize()?;
    let database = burncloud_database::create_database_with_url(&burncloud_database::sqlite_url(
        &temp
            .path()
            .join("test.db")
            .to_string_lossy()
            .replace('\\', "/"),
        cfg!(windows),
        true,
    ))
    .await?;
    let store = burncloud_database_sys::DownloadDB::new_with_db(database).await?;
    let manager = test_manager(store)?;
    let url = "https://huggingface.co/org/model/resolve/main/model.gguf";
    let dir = directory.to_string_lossy();
    let id = manager.db.insert_task(url, &dir, "model").await?;
    let checksum = "sha256:84d89877f0d4041efb6bf91a16f0248f2fd573e6af05c19f96bedb9f882f7882";
    manager
        .set_task_identity(
            id,
            "org/model",
            "huggingface",
            "main",
            "model.gguf",
            url,
            checksum,
        )
        .await?;
    manager
        .db
        .update_task_progress(id, "downloading", (10, 5, 2))
        .await?;
    let snapshot = manager.get_task(id).await?.ok_or("快照不存在")?;
    assert_eq!(
        (
            snapshot.completed_bytes,
            snapshot.total_bytes,
            snapshot.download_speed
        ),
        (5, Some(10), 2)
    );

    let path = directory.join("model");
    tokio::fs::write(&path, b"0123456789").await?;
    manager
        .db
        .mark_completed(id, &path.to_string_lossy(), 10, 10, true)
        .await?;
    manager.mark_task_verified(id, checksum).await?;

    let record = manager
        .find_reusable_record(url, &dir, "model")
        .await?
        .ok_or("已校验文件应可复用")?;
    let reused = super::handle_from_record(&record)?;
    assert_eq!(reused.task_id, id);
    assert_eq!(reused.status, super::DownloadTaskStatus::Succeeded);
    assert_eq!(manager.wait_for_task(id).await?, path);
    assert!(manager.cancel_task(id).await.is_err());
    Ok(())
}

#[tokio::test]
async fn existing_model_is_recovered_by_verified_digest_when_filename_changed(
) -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let model_root = temp.path().join("models");
    let previous = std::env::var_os("BURNCLOUD_MODEL_DATA_DIR");
    let _restore = RestoreModelDataDirectory(previous);
    std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", &model_root);

    let database = burncloud_database::create_database_with_url(&burncloud_database::sqlite_url(
        &temp
            .path()
            .join("recovery.db")
            .to_string_lossy()
            .replace('\\', "/"),
        cfg!(windows),
        true,
    ))
    .await?;
    let checksum = "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    let relative_directory = format!(
        "models/hf-mirror/Qwen_Qwen3-4B-GGUF/main/{}",
        checksum.trim_start_matches("sha256:")
    );
    let recovered_directory = model_root
        .join("hf-mirror/Qwen_Qwen3-4B-GGUF/main")
        .join(checksum.trim_start_matches("sha256:"));
    tokio::fs::create_dir_all(&recovered_directory).await?;
    let original_path = recovered_directory.join("Qwen3-4B-GGUF");
    tokio::fs::write(&original_path, b"hello").await?;
    // 不完整的新版本文件存在时，仍需验证并恢复旧版仓库名下的完整文件。
    tokio::fs::write(recovered_directory.join("Qwen3-4B-Q4_K_M.gguf"), b"partial").await?;

    let task_id = crate::catalog::recover_existing_task(
        Arc::new(database),
        "Qwen/Qwen3-4B-GGUF",
        "hf-mirror",
        "main",
        "Qwen3-4B-Q4_K_M.gguf",
        "https://hf-mirror.com/Qwen/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-Q4_K_M.gguf",
        checksum,
        &relative_directory,
    )
    .await?;

    assert!(task_id.is_some(), "应登记内容摘要匹配的本机工件");
    assert!(original_path.is_file(), "恢复不能移动或删除原文件");
    assert_eq!(
        tokio::fs::read(recovered_directory.join("Qwen3-4B-Q4_K_M.gguf")).await?,
        b"partial",
        "摘要不匹配的新文件不覆盖，也不代替完整旧文件"
    );
    Ok(())
}
