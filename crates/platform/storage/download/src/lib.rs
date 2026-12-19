//! 提供基于 `edl` 与稳定数据库任务 ID 的常规下载管理，以及独立的原生 HTTP 运行时归档下载。

mod catalog;
mod error;
mod executor;
#[allow(dead_code, reason = "任务 003 的 HTTP 传输接入后移除此阶段标注")]
mod http;
mod manager;
mod monitor;
mod operations;
mod utils;

pub use catalog::{
    catalog_downloads, catalog_downloads_local, existing_download_file, find_verified_task,
    recover_existing_task, CatalogDownload,
};
pub use error::DownloadError;
pub use manager::{DownloadManager, DownloadTaskHandle, DownloadTaskSnapshot, DownloadTaskStatus};
mod runtime_http;
pub use runtime_http::{
    download_runtime_archive, RuntimeArchive, RuntimeDownloadError, RuntimeDownloadProgress,
    VerifiedArchive,
};
