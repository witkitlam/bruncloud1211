#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "测试只使用固定的本地序列化输入"
)]

use super::*;

#[test]
fn executor_exit_has_an_actionable_public_error() {
    assert_eq!(
        deployment_failure_details("下载任务失败：下载执行器意外退出，请重新尝试"),
        (
            "download_executor_exited",
            "下载程序意外退出，请重新选择模型重试"
        )
    );
}

#[test]
fn deployment_failure_guidance_is_specific_and_does_not_expose_details() {
    assert_eq!(
        deployment_failure_details("无效的下载目录：模型目标不是普通文件"),
        (
            "model_target_invalid",
            "模型保存位置不是普通文件，请检查该位置后重试"
        )
    );
    assert_eq!(
        deployment_failure_details("unknown private diagnostic"),
        (
            "deployment_failed",
            "模型准备失败，请重试；如果仍失败，请联系开发人员并说明发生的步骤"
        )
    );
    assert_eq!(
        deployment_failure_details("下载任务失败：private diagnostic"),
        (
            "model_download_failed",
            "模型下载失败，请检查网络和磁盘空间后重试"
        )
    );
    assert_eq!(
        deployment_failure_details("下载执行器错误：调用 edl RPC 失败"),
        (
            "download_executor_unresponsive",
            "下载程序没有及时响应，请稍后重试"
        )
    );
}
use burncloud_database::{create_database_with_url, sqlite_url};
use serde_json::json;
use std::sync::Arc;
use tempfile::NamedTempFile;
use uuid::Uuid;

#[tokio::test]
async fn existing_matching_model_is_recovered_without_a_download_record(
) -> Result<(), Box<dyn std::error::Error>> {
    struct RestoreModelDirectory(Option<std::ffi::OsString>);
    impl Drop for RestoreModelDirectory {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", value),
                None => std::env::remove_var("BURNCLOUD_MODEL_DATA_DIR"),
            }
        }
    }
    let directory = tempfile::tempdir()?;
    let _restore = RestoreModelDirectory(std::env::var_os("BURNCLOUD_MODEL_DATA_DIR"));
    std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", directory.path());
    let database = Arc::new(
        create_database_with_url(&sqlite_url(
            &directory.path().join("test.db").to_string_lossy(),
            cfg!(windows),
            true,
        ))
        .await?,
    );
    let command = DeploymentCommand {
        model: "Qwen/Qwen3-4B-GGUF".into(),
        source: ModelSource::HfMirror,
        revision: "main".into(),
        variant_id: "model.gguf".into(),
        checksum: "sha256:84d89877f0d4041efb6bf91a16f0248f2fd573e6af05c19f96bedb9f882f7882".into(),
        backend: RequestedBackend::Auto,
    };
    let local = directory
        .path()
        .join(storage_directory(&command).trim_start_matches("models/"));
    tokio::fs::create_dir_all(&local).await?;
    tokio::fs::write(local.join("Qwen3-4B-GGUF"), b"0123456789").await?;
    let uri = "https://hf-mirror.com/Qwen/Qwen3-4B-GGUF/resolve/main/model.gguf";

    let id = find_verified_download(database.clone(), &command, uri)
        .await?
        .ok_or("完整且摘要匹配的已有文件应能安全复用")?;
    let store = burncloud_database_sys::DownloadDB::new_shared_db(database.clone()).await?;
    let record = store.get_by_id(id).await?.ok_or("缺少恢复记录")?;
    assert_eq!(record.status, "succeeded");
    assert_eq!(
        record.actual_sha256.as_deref(),
        Some(command.checksum.as_str())
    );
    assert_eq!(
        tokio::fs::read(local.join("Qwen3-4B-GGUF")).await?,
        b"0123456789"
    );
    let mut other = command.clone();
    other.revision = "other".into();
    let other_dir = directory
        .path()
        .join(storage_directory(&other).trim_start_matches("models/"));
    tokio::fs::create_dir_all(&other_dir).await?;
    let damaged = other_dir.join("Qwen3-4B-GGUF");
    tokio::fs::write(&damaged, b"damaged").await?;
    let other_uri = "https://hf-mirror.com/Qwen/Qwen3-4B-GGUF/resolve/other/model.gguf";
    assert_eq!(
        find_verified_download(database.clone(), &other, other_uri).await?,
        None
    );
    let original_dir = storage_directory(&other);
    let new_dir = collision_free_directory(other_uri, &original_dir, Uuid::nil()).await?;
    assert_ne!(new_dir, original_dir);
    assert!(new_dir.starts_with(&format!("{original_dir}/retry-")));
    assert_eq!(tokio::fs::read(damaged).await?, b"damaged");
    #[cfg(unix)]
    {
        let mut linked = command.clone();
        linked.revision = "linked".into();
        let link_dir = directory
            .path()
            .join(storage_directory(&linked).trim_start_matches("models/"));
        tokio::fs::create_dir_all(&link_dir).await?;
        let outside = tempfile::NamedTempFile::new()?;
        std::os::unix::fs::symlink(outside.path(), link_dir.join("Qwen3-4B-GGUF"))?;
        let link_uri = "https://hf-mirror.com/Qwen/Qwen3-4B-GGUF/resolve/linked/model.gguf";
        assert!(find_verified_download(database, &linked, link_uri)
            .await
            .is_err());
    }
    Ok(())
}

#[tokio::test]
async fn verified_old_directory_artifact_is_reused_by_full_identity(
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let models = directory.path().join("models");
    tokio::fs::create_dir_all(&models).await?;
    struct RestoreModelDirectory(Option<std::ffi::OsString>);
    impl Drop for RestoreModelDirectory {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", value),
                None => std::env::remove_var("BURNCLOUD_MODEL_DATA_DIR"),
            }
        }
    }
    let _restore = RestoreModelDirectory(std::env::var_os("BURNCLOUD_MODEL_DATA_DIR"));
    std::env::set_var("BURNCLOUD_MODEL_DATA_DIR", &models);
    let db_path = directory.path().join("test.db");
    let database = Arc::new(
        create_database_with_url(&sqlite_url(&db_path.to_string_lossy(), cfg!(windows), true))
            .await?,
    );
    let store = burncloud_database_sys::DownloadDB::new_shared_db(database.clone()).await?;
    let file = models.join("model.gguf");
    tokio::fs::write(&file, b"0123456789").await?;
    let uri = "https://hf-mirror.com/Qwen/Qwen3-4B-GGUF/resolve/main/model.gguf";
    let checksum = "sha256:84d89877f0d4041efb6bf91a16f0248f2fd573e6af05c19f96bedb9f882f7882";
    let command = DeploymentCommand {
        model: "Qwen/Qwen3-4B-GGUF".into(),
        source: ModelSource::HfMirror,
        revision: "main".into(),
        variant_id: "model.gguf".into(),
        checksum: checksum.into(),
        backend: RequestedBackend::Auto,
    };
    let id = store
        .insert_task(uri, &models.to_string_lossy(), "model.gguf")
        .await?;
    store
        .set_identity(
            id,
            &command.model,
            command.source.as_str(),
            &command.revision,
            &command.variant_id,
            uri,
            checksum,
        )
        .await?;
    store
        .update_task_progress(id, "downloading", (10, 10, 0))
        .await?;
    store
        .mark_completed(id, &file.to_string_lossy(), 10, 10, true)
        .await?;
    store.mark_verified(id, checksum).await?;
    assert_eq!(
        find_verified_download(database.clone(), &command, uri).await?,
        Some(id)
    );
    let mut different = command.clone();
    different.checksum = format!("sha256:{}", "a".repeat(64));
    assert_eq!(
        find_verified_download(database, &different, uri).await?,
        None
    );
    Ok(())
}

#[tokio::test]
async fn download_progress_is_saved_and_does_not_discard_cancellation(
) -> Result<(), Box<dyn std::error::Error>> {
    let database_file = NamedTempFile::new()?;
    let database_url = sqlite_url(&database_file.path().to_string_lossy(), cfg!(windows), true);
    let store = DeploymentStore::new(Arc::new(create_database_with_url(&database_url).await?));
    let command = DeploymentCommand {
        model: "Qwen/Qwen3-4B-GGUF".to_string(),
        source: ModelSource::HfMirror,
        revision: "main".to_string(),
        variant_id: "Qwen3-4B-Q4_K_M.gguf".to_string(),
        checksum: format!("sha256:{}", "a".repeat(64)),
        backend: RequestedBackend::Auto,
    };
    let (task, _) = store
        .insert_or_join(LOCAL_OWNER_ID, Uuid::new_v4(), &command)
        .await
        .map_err(|error| error.message)?;
    let mut running = task.clone();
    running.status = TaskStatus::Running;
    running.cancel_requested = true;
    running.row_version += 1;
    store
        .compare_update(&task, &running)
        .await
        .map_err(|error| error.message)?
        .ok_or("状态冲突")?;
    let snapshot = burncloud_download::DownloadTaskSnapshot {
        task_id: 7,
        url: "https://example.com/model.gguf".into(),
        download_dir: std::path::PathBuf::from("/tmp"),
        filename: "model.gguf".into(),
        status: burncloud_download::DownloadTaskStatus::Downloading,
        completed_bytes: 500,
        total_bytes: Some(1000),
        download_speed: 50,
        error: None,
        final_path: None,
        actual_sha256: None,
    };
    let updated = save_download_progress(&store, task.task_id, &snapshot).await?;
    assert!(updated.cancel_requested);
    assert_eq!(updated.model_download.task_id.as_deref(), Some("7"));
    assert_eq!(updated.model_download.completed_bytes, 500);
    assert_eq!(updated.model_download.total_bytes, Some(1000));
    Ok(())
}

#[tokio::test]
async fn verified_model_is_recorded_for_later_reuse() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let db_path = directory.path().join("test.db");
    let database = Arc::new(
        create_database_with_url(&sqlite_url(&db_path.to_string_lossy(), cfg!(windows), true))
            .await?,
    );
    let store = burncloud_database_sys::DownloadDB::new_shared_db(database.clone()).await?;
    let file = directory.path().join("model.gguf");
    tokio::fs::write(&file, b"0123456789").await?;
    let task_id = store
        .insert_task(
            "https://example.com/model.gguf",
            &directory.path().to_string_lossy(),
            "model.gguf",
        )
        .await?;
    store
        .update_task_progress(task_id, "downloading", (10, 10, 0))
        .await?;
    store
        .mark_completed(task_id, &file.to_string_lossy(), 10, 10, true)
        .await?;
    let manager = DownloadManager::with_database(database).await?;
    let expected = "sha256:84d89877f0d4041efb6bf91a16f0248f2fd573e6af05c19f96bedb9f882f7882";
    let digest = verify_download(&manager, task_id, &file, expected).await?;
    assert_eq!(
        digest.as_deref(),
        Some(expected.trim_start_matches("sha256:"))
    );
    let saved = manager.get_task(task_id).await?.ok_or("缺少下载记录")?;
    assert_eq!(
        saved.status,
        burncloud_download::DownloadTaskStatus::Succeeded
    );
    assert_eq!(saved.actual_sha256.as_deref(), Some(expected));

    tokio::fs::write(&file, b"corrupted after verification").await?;
    assert!(verify_download(&manager, task_id, &file, expected)
        .await?
        .is_none());
    assert_eq!(
        manager
            .get_task(task_id)
            .await?
            .ok_or("缺少下载记录")?
            .status,
        burncloud_download::DownloadTaskStatus::Failed
    );

    let bad_file = directory.path().join("damaged.gguf");
    tokio::fs::write(&bad_file, b"damaged").await?;
    let bad_id = store
        .insert_task(
            "https://example.com/damaged.gguf",
            &directory.path().to_string_lossy(),
            "damaged.gguf",
        )
        .await?;
    store
        .update_task_progress(bad_id, "downloading", (7, 7, 0))
        .await?;
    store
        .mark_completed(bad_id, &bad_file.to_string_lossy(), 7, 7, true)
        .await?;
    assert!(verify_download(&manager, bad_id, &bad_file, expected)
        .await?
        .is_none());
    let bad = manager.get_task(bad_id).await?.ok_or("缺少损坏记录")?;
    assert_eq!(bad.status, burncloud_download::DownloadTaskStatus::Failed);

    let missing_id = store
        .insert_task(
            "https://example.com/missing.gguf",
            &directory.path().to_string_lossy(),
            "missing.gguf",
        )
        .await?;
    store
        .update_task_progress(missing_id, "downloading", (7, 7, 0))
        .await?;
    store
        .mark_completed(missing_id, &bad_file.to_string_lossy(), 7, 7, true)
        .await?;
    assert!(verify_download(
        &manager,
        missing_id,
        &directory.path().join("missing.gguf"),
        expected
    )
    .await
    .is_err());
    let missing = manager.get_task(missing_id).await?.ok_or("缺少失败记录")?;
    assert_eq!(
        missing.status,
        burncloud_download::DownloadTaskStatus::Failed
    );
    Ok(())
}

#[test]
fn submit_response_keeps_reused_at_the_top_level() {
    let value = serde_json::to_value(SubmitEnvelope {
        success: true,
        data: json!({"task_id": "task-1"}),
        reused: true,
    })
    .expect("固定响应应可序列化");

    assert_eq!(value["success"], true);
    assert_eq!(value["reused"], true);
    assert_eq!(value["data"]["task_id"], "task-1");
}

#[test]
fn deployment_task_response_serializes_the_request_checksum() {
    let progress = || BranchData {
        status: "queued".into(),
        stage: None,
        detail: None,
        task_id: None,
        completed_bytes: 0,
        total_bytes: None,
        download_speed: 0,
        actual_sha256: None,
        error: None,
    };
    let value = serde_json::to_value(DeploymentData {
        task_id: "c9471f6d-649f-464d-8a3d-1ab02be7bcf9".into(),
        status: "queued".into(),
        model: "Qwen/Qwen3-8B".into(),
        source: "hf-mirror".into(),
        revision: "main".into(),
        variant_id: "Q4_K_M.gguf".into(),
        checksum: format!("sha256:{}", "a".repeat(64)),
        backend: "auto".into(),
        stage: "preflight".into(),
        cancel_requested: false,
        model_download: progress(),
        runtime: progress(),
        deployment: None,
        ready_to_chat: false,
        error: None,
        cleanup_error: None,
        created_at: "2026-12-03T00:00:00Z".into(),
        updated_at: "2026-12-03T00:00:00Z".into(),
        finished_at: None,
    })
    .expect("部署任务应可序列化");

    assert_eq!(value["checksum"], format!("sha256:{}", "a".repeat(64)));
}

#[test]
fn missing_backend_defaults_to_auto() {
    let request: SubmitRequest = serde_json::from_value(json!({
        "model": "Qwen/Qwen2.5-0.5B-Instruct-GGUF",
        "source": "hf-mirror",
        "revision": "main",
        "variant_id": "qwen2.5-0.5b-instruct-q4_k_m.gguf",
        "checksum": "sha256:74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db"
    }))
    .expect("backend 缺省时应使用 auto");

    let command = validate_request(request).expect("固定凭据应通过校验");
    assert_eq!(command.backend, RequestedBackend::Auto);
}

#[test]
fn cuda_backend_preflight_rejects_request_without_falling_back_to_cpu() {
    assert_eq!(
        unsupported_backend_preflight(RequestedBackend::Cuda),
        Some((
            "unsupported_backend",
            "当前固定 Gitee 运行时来源没有 CUDA 资源",
        ))
    );
    assert_eq!(unsupported_backend_preflight(RequestedBackend::Auto), None);
    assert_eq!(unsupported_backend_preflight(RequestedBackend::Cpu), None);
}

#[test]
fn runtime_preparation_errors_keep_stable_codes_without_exposing_diagnostics() {
    assert_eq!(
        runtime_failure_details(
            "PlanFailed: runtime launch planning failed: 当前可用内存不足以安全启动一个模型槽位; available=private"
        ),
        Some((
            "insufficient_available_memory",
            "当前可用内存不足以安全启动该模型，请关闭其他占内存程序后重试"
        ))
    );
    assert_eq!(
        runtime_failure_details(
            "runtime preparation failed: runtime_checksum_mismatch: local path secret",
        ),
        Some(("runtime_checksum_mismatch", "运行时归档 SHA-256 校验失败",))
    );
    assert_eq!(
        runtime_failure_details("runtime preparation failed: runtime_archive_io: disk error"),
        Some(("runtime_archive_io", "运行时归档处理失败"))
    );
    assert_eq!(
        runtime_failure_details("runtime preparation failed: unknown: detail"),
        None
    );
}

#[tokio::test]
async fn runtime_preparation_failure_is_persisted_as_a_terminal_deployment() {
    let database_file = NamedTempFile::new().expect("创建临时数据库文件");
    let database_url = sqlite_url(&database_file.path().to_string_lossy(), cfg!(windows), true);
    let database = Arc::new(
        create_database_with_url(&database_url)
            .await
            .expect("初始化部署测试数据库"),
    );
    let store = DeploymentStore::new(database);
    let command = DeploymentCommand {
        model: "Qwen/Qwen2.5-1.5B-Instruct".to_string(),
        source: ModelSource::HuggingFace,
        revision: "main".to_string(),
        variant_id: "Qwen2.5-1.5B-Instruct-Q4_K_M.gguf".to_string(),
        checksum: format!("sha256:{}", "a".repeat(64)),
        backend: RequestedBackend::Auto,
    };
    let (queued, _) = store
        .insert_or_join(LOCAL_OWNER_ID, Uuid::new_v4(), &command)
        .await
        .expect("登记部署任务");

    let mut downloading = queued.clone();
    downloading.status = TaskStatus::Running;
    downloading.stage = DeploymentStage::DownloadingModel;
    downloading.model_download.status = TaskStatus::Running;
    downloading.model_download.stage = Some(DeploymentStage::DownloadingModel);
    downloading.updated_at = now();
    downloading.row_version += 1;
    let downloading = store
        .compare_update(&queued, &downloading)
        .await
        .expect("写入模型下载状态")
        .expect("模型下载状态未发生竞争");

    let mut starting = downloading.clone();
    starting.model_download.status = TaskStatus::Succeeded;
    starting.model_download.stage = Some(DeploymentStage::Verifying);
    starting.model_download.detail = Some("模型文件已下载并完成校验".to_string());
    starting.stage = DeploymentStage::Starting;
    starting.updated_at = now();
    starting.row_version += 1;
    let starting = store
        .compare_update(&downloading, &starting)
        .await
        .expect("写入运行时启动状态")
        .expect("运行时启动状态未发生竞争");

    let mut preparing_runtime = starting.clone();
    mark_runtime_preparing(&mut preparing_runtime);
    let starting = store
        .compare_update(&starting, &preparing_runtime)
        .await
        .expect("写入运行时准备状态")
        .expect("运行时准备状态未发生竞争");
    assert_eq!(starting.runtime.status, TaskStatus::Running);
    assert_eq!(
        starting.runtime.stage,
        Some(DeploymentStage::PreparingRuntime)
    );

    fail_task(&store, &starting, "runtime_probe_failed", "运行时探测失败")
        .await
        .expect("运行时准备失败应能持久化终态");

    let failed = store
        .load(LOCAL_OWNER_ID, starting.task_id)
        .await
        .expect("读取部署终态")
        .expect("部署记录仍存在");
    assert_eq!(failed.status, TaskStatus::Failed);
    assert_eq!(failed.runtime.status, TaskStatus::Failed);
    assert_eq!(
        failed
            .runtime
            .error
            .as_ref()
            .map(|error| error.code.as_str()),
        Some("runtime_probe_failed")
    );
    assert!(failed.finished_at.is_some());
}

#[tokio::test]
async fn startup_recovery_interrupts_previous_session_tasks() {
    let database_file = NamedTempFile::new().expect("创建临时数据库文件");
    let database_url = sqlite_url(&database_file.path().to_string_lossy(), cfg!(windows), true);
    let database = Arc::new(
        create_database_with_url(&database_url)
            .await
            .expect("初始化部署测试数据库"),
    );
    let store = DeploymentStore::new(database.clone());
    let previous_session = Uuid::new_v4();
    let next_session = Uuid::new_v4();
    let command = DeploymentCommand {
        model: "Qwen/Qwen2.5-1.5B-Instruct".to_string(),
        source: ModelSource::HuggingFace,
        revision: "main".to_string(),
        variant_id: "Qwen2.5-1.5B-Instruct-Q4_K_M.gguf".to_string(),
        checksum: format!("sha256:{}", "b".repeat(64)),
        backend: RequestedBackend::Auto,
    };
    let (queued, _) = store
        .insert_or_join(LOCAL_OWNER_ID, previous_session, &command)
        .await
        .expect("登记上次会话部署任务");
    let mut running = queued.clone();
    running.status = TaskStatus::Running;
    running.stage = DeploymentStage::Starting;
    running.model_download.status = TaskStatus::Succeeded;
    running.model_download.stage = Some(DeploymentStage::Verifying);
    running.runtime.status = TaskStatus::Running;
    running.runtime.stage = Some(DeploymentStage::PreparingRuntime);
    running.updated_at = now();
    running.row_version += 1;
    store
        .compare_update(&queued, &running)
        .await
        .expect("写入上次会话运行态")
        .expect("上次会话运行态未发生竞争");

    recover_incomplete_deployments(database, next_session)
        .await
        .expect("启动恢复应成功");

    let recovered = store
        .load(LOCAL_OWNER_ID, queued.task_id)
        .await
        .expect("读取恢复后的任务")
        .expect("恢复任务仍存在");
    assert_eq!(recovered.status, TaskStatus::Interrupted);
    assert_eq!(recovered.runtime.status, TaskStatus::Interrupted);
    assert_eq!(
        recovered.error.as_ref().map(|error| error.code.as_str()),
        Some("service_restarted")
    );
    assert!(recovered.finished_at.is_some());
}

#[tokio::test]
async fn early_deployment_failure_closes_all_nonterminal_branches() {
    let database_file = NamedTempFile::new().expect("创建临时数据库文件");
    let database_url = sqlite_url(&database_file.path().to_string_lossy(), cfg!(windows), true);
    let database = Arc::new(
        create_database_with_url(&database_url)
            .await
            .expect("初始化部署测试数据库"),
    );
    let store = DeploymentStore::new(database);
    let command = DeploymentCommand {
        model: "Qwen/Qwen2.5-1.5B-Instruct".to_string(),
        source: ModelSource::HuggingFace,
        revision: "main".to_string(),
        variant_id: "Qwen2.5-1.5B-Instruct-Q4_K_M.gguf".to_string(),
        checksum: format!("sha256:{}", "c".repeat(64)),
        backend: RequestedBackend::Auto,
    };
    let (queued, _) = store
        .insert_or_join(LOCAL_OWNER_ID, Uuid::new_v4(), &command)
        .await
        .expect("登记部署任务");

    let mut running = queued.clone();
    running.status = TaskStatus::Running;
    running.stage = DeploymentStage::DownloadingModel;
    running.model_download.status = TaskStatus::Running;
    running.model_download.stage = Some(DeploymentStage::DownloadingModel);
    running.updated_at = now();
    running.row_version += 1;
    let running = store
        .compare_update(&queued, &running)
        .await
        .expect("写入模型下载状态")
        .expect("模型下载状态未发生竞争");

    finalize_unhandled_failure(
        &store,
        running.task_id,
        "deployment_failed",
        "模拟后台准备失败",
    )
    .await
    .expect("后台失败应能写入终态");

    let failed = store
        .load(LOCAL_OWNER_ID, running.task_id)
        .await
        .expect("读取部署终态")
        .expect("部署记录仍存在");
    assert_eq!(failed.status, TaskStatus::Failed);
    assert_eq!(failed.model_download.status, TaskStatus::Failed);
    assert_eq!(failed.runtime.status, TaskStatus::Failed);
    assert!(failed.finished_at.is_some());
}
