#![allow(
    clippy::panic_in_result_fn,
    reason = "测试使用 Result 传播文件错误，并用断言验证路径边界"
)]

use super::{normalize_download_dir_under, validate_model_data_dir};

#[test]
fn explicit_model_directory_must_be_an_absolute_non_root_path_without_parent_traversal() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().join("模型");
    assert_eq!(
        validate_model_data_dir(directory.clone()).unwrap(),
        directory
    );
    assert!(validate_model_data_dir(std::path::PathBuf::from("relative/models")).is_err());
    assert!(validate_model_data_dir(temporary.path().join("..").join("other")).is_err());
    assert!(
        validate_model_data_dir(temporary.path().ancestors().last().unwrap().to_path_buf())
            .is_err()
    );
}

#[tokio::test]
async fn user_data_directory_stays_inside_its_model_root() -> Result<(), Box<dyn std::error::Error>>
{
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().join("用户 数据").join("models");
    let result = normalize_download_dir_under("models/Qwen", &root).await?;
    assert_eq!(
        tokio::fs::canonicalize(&result).await?,
        tokio::fs::canonicalize(root.join("Qwen")).await?
    );
    let absolute = tokio::fs::canonicalize(&root).await?.join("Qwen");
    let result =
        normalize_download_dir_under(absolute.to_str().ok_or("路径不是 UTF-8")?, &root).await?;
    assert_eq!(
        tokio::fs::canonicalize(result).await?,
        tokio::fs::canonicalize(absolute).await?
    );
    assert!(normalize_download_dir_under("models/../outside", &root)
        .await
        .is_err());
    let outside = temporary.path().join("outside");
    assert!(
        normalize_download_dir_under(outside.to_str().ok_or("路径不是 UTF-8")?, &root)
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn model_root_filesystem_failures_keep_a_safe_operation_and_os_category() {
    let temporary = tempfile::tempdir().expect("临时目录");
    let blocked_root = temporary.path().join("模型根目录");
    std::fs::write(&blocked_root, b"not a directory").expect("创建阻塞文件");

    let error = normalize_download_dir_under("models/Qwen", &blocked_root)
        .await
        .expect_err("文件不能作为模型目录");
    match error {
        crate::error::DownloadError::DirectoryIo { operation, source } => {
            assert_eq!(operation, "create_model_root");
            assert_eq!(source.kind(), std::io::ErrorKind::AlreadyExists);
        }
        error => panic!("预期 DirectoryIo，实际为 {error:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn symbolic_link_cannot_escape_model_root() -> Result<(), Box<dyn std::error::Error>> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().join("models");
    let outside = temporary.path().join("outside");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&outside)?;
    std::os::unix::fs::symlink(&outside, root.join("link"))?;
    assert!(normalize_download_dir_under("models/link/target", &root)
        .await
        .is_err());
    assert!(!outside.join("target").exists());
    Ok(())
}
