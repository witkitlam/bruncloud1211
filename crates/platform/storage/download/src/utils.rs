use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Component, Path, PathBuf};

#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};

use tokio::net::lookup_host;
use url::Url;

use crate::error::{directory_io, DownloadError, Result};

/// 从模型文件 URL 中提取实际工件文件名；仓库页面链接保留仓库名行为。
pub(super) fn extract_filename_from_url(url: &str) -> Option<String> {
    let path = url.split('?').next()?;
    if let Some((_, artifact_path)) = path.split_once("/resolve/") {
        return artifact_path
            .rsplit('/')
            .find(|segment| !segment.is_empty())
            .map(str::to_string);
    }

    let before_action = path.strip_suffix("/repo")?;

    before_action
        .rsplit('/')
        .find(|segment| !segment.is_empty())
        .map(str::to_string)
}

/// 返回旧版 BurnCloud 曾使用的仓库名文件名，供摘要校验后恢复原有本地模型。
pub(super) fn extract_legacy_repository_filename_from_url(url: &str) -> Option<String> {
    let path = url.split('?').next()?;
    let (repository_path, _) = path.split_once("/resolve/")?;
    repository_path
        .rsplit('/')
        .find(|segment| !segment.is_empty())
        .map(str::to_string)
}

pub(super) async fn validate_url(url: &str) -> Result<Url> {
    let mut parsed =
        Url::parse(url).map_err(|error| DownloadError::InvalidUrl(error.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(DownloadError::InvalidUrl(
            "仅允许 HTTP 或 HTTPS".to_string(),
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| DownloadError::InvalidUrl("URL 缺少主机名".to_string()))?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| DownloadError::InvalidUrl("URL 缺少有效端口".to_string()))?;

    let ip_literal = host
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(host)
        .parse::<IpAddr>();
    let addresses = match ip_literal {
        Ok(address) => vec![address],
        Err(_) => lookup_host((host, port))
            .await
            .map_err(|error| DownloadError::DnsResolutionFailed(error.to_string()))?
            .map(|address| address.ip())
            .collect(),
    };
    validate_resolved_addresses(&addresses)?;
    parsed.set_fragment(None);
    Ok(parsed)
}

fn validate_resolved_addresses(addresses: &[IpAddr]) -> Result<()> {
    if addresses.is_empty() {
        return Err(DownloadError::DnsResolutionFailed(
            "DNS 查询未返回地址".to_string(),
        ));
    }
    if addresses.iter().any(is_non_public_address) {
        return Err(DownloadError::UnsafeTargetAddress);
    }
    Ok(())
}

pub(super) async fn normalize_download_dir(dir: &str) -> Result<PathBuf> {
    let models_dir = model_data_dir()?;
    normalize_download_dir_under(dir, &models_dir).await
}

pub(super) fn model_data_dir() -> Result<PathBuf> {
    if let Some(configured) = std::env::var_os("BURNCLOUD_MODEL_DATA_DIR") {
        return validate_model_data_dir(PathBuf::from(configured));
    }
    Ok(dirs::data_local_dir()
        .ok_or_else(|| DownloadError::InvalidDirectory("无法找到用户数据目录".to_string()))?
        .join("BurnCloud")
        .join("models"))
}

fn validate_model_data_dir(directory: PathBuf) -> Result<PathBuf> {
    if !directory.is_absolute()
        || directory.parent().is_none()
        || directory
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(DownloadError::InvalidDirectory(
            "模型目录必须是绝对路径且不能包含 ..".to_string(),
        ));
    }
    Ok(directory)
}

async fn normalize_download_dir_under(dir: &str, models_dir: &Path) -> Result<PathBuf> {
    tokio::fs::create_dir_all(models_dir)
        .await
        .map_err(|error| directory_io("create_model_root", error))?;
    let models_dir = tokio::fs::canonicalize(models_dir)
        .await
        .map_err(|error| directory_io("resolve_model_root", error))?;

    let requested = Path::new(dir);
    let candidate = if requested.is_absolute() {
        #[cfg(windows)]
        {
            // canonicalize 返回扩展长度路径，先统一绝对输入的表示才能继续执行同一套边界检查。
            to_extended_windows_path(requested)
        }
        #[cfg(not(windows))]
        {
            requested.to_path_buf()
        }
    } else {
        models_dir.join(requested.strip_prefix("models").unwrap_or(requested))
    };
    if requested
        .components()
        .any(|component| matches!(component, Component::ParentDir))
        || !candidate.starts_with(&models_dir)
    {
        return Err(DownloadError::InvalidDirectory(
            "目录必须位于用户数据目录的 models 子目录内".to_string(),
        ));
    }
    ensure_existing_path_inside(&models_dir, &candidate).await?;

    tokio::fs::create_dir_all(&candidate)
        .await
        .map_err(|error| directory_io("create_variant_directory", error))?;
    let candidate = tokio::fs::canonicalize(candidate)
        .await
        .map_err(|error| directory_io("resolve_variant_directory", error))?;
    if !candidate.starts_with(&models_dir) {
        return Err(DownloadError::InvalidDirectory(
            "目录解析后超出用户数据目录的 models 子目录".to_string(),
        ));
    }

    #[cfg(windows)]
    let candidate = to_regular_windows_path(&candidate)
        .ok_or_else(|| DownloadError::InvalidDirectory("Windows 路径格式转换失败".to_string()))?;

    Ok(candidate)
}

pub(super) async fn existing_database_file(final_path: &str) -> Result<Option<PathBuf>> {
    let path = PathBuf::from(final_path);
    if !path.is_absolute() {
        return Ok(None);
    }

    match tokio::fs::symlink_metadata(&path).await {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(DownloadError::Failed(format!(
                "检查数据库下载文件失败：{error}"
            )))
        }
    }

    let models_root = model_data_dir()?;
    let canonical_root = match tokio::fs::canonicalize(&models_root).await {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(DownloadError::Failed(format!(
                "检查模型数据目录失败：{error}"
            )))
        }
    };
    let canonical_file = match tokio::fs::canonicalize(&path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(DownloadError::Failed(format!(
                "解析数据库下载文件失败：{error}"
            )))
        }
    };
    if !canonical_file.starts_with(&canonical_root) {
        return Ok(None);
    }
    Ok(Some(path))
}

#[cfg(windows)]
fn to_extended_windows_path(path: &Path) -> PathBuf {
    let path_units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let extended_prefix = "\\\\?\\".encode_utf16().collect::<Vec<_>>();
    let slash_extended_prefix = "//?/".encode_utf16().collect::<Vec<_>>();
    if path_units.starts_with(&extended_prefix) || path_units.starts_with(&slash_extended_prefix) {
        return PathBuf::from(OsString::from_wide(&normalize_windows_separators(
            &path_units,
        )));
    }

    let unc_prefix = "\\\\".encode_utf16().collect::<Vec<_>>();
    let slash_unc_prefix = "//".encode_utf16().collect::<Vec<_>>();
    let mut extended_units = extended_prefix;
    if path_units.starts_with(&unc_prefix) {
        extended_units.extend("UNC\\".encode_utf16());
        append_windows_path_units(&mut extended_units, &path_units[unc_prefix.len()..]);
    } else if path_units.starts_with(&slash_unc_prefix) {
        extended_units.extend("UNC\\".encode_utf16());
        append_windows_path_units(&mut extended_units, &path_units[slash_unc_prefix.len()..]);
    } else {
        append_windows_path_units(&mut extended_units, &path_units);
    }
    PathBuf::from(OsString::from_wide(&extended_units))
}

#[cfg(windows)]
fn to_regular_windows_path(path: &Path) -> Option<PathBuf> {
    let path_units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let extended_prefix = "\\\\?\\".encode_utf16().collect::<Vec<_>>();
    let slash_extended_prefix = "//?/".encode_utf16().collect::<Vec<_>>();
    let path_units = if path_units.starts_with(&extended_prefix) {
        &path_units[extended_prefix.len()..]
    } else if path_units.starts_with(&slash_extended_prefix) {
        &path_units[slash_extended_prefix.len()..]
    } else {
        // 统一分隔符，避免数据库记录与执行器返回路径使用不同表示。
        let regular_units = normalize_windows_separators(&path_units);
        return Some(PathBuf::from(OsString::from_wide(&regular_units)));
    };

    let unc_prefix = "UNC\\".encode_utf16().collect::<Vec<_>>();
    let slash_unc_prefix = "UNC/".encode_utf16().collect::<Vec<_>>();
    let (path_units, mut regular_units) = if path_units.starts_with(&unc_prefix) {
        (
            &path_units[unc_prefix.len()..],
            "\\\\".encode_utf16().collect(),
        )
    } else if path_units.starts_with(&slash_unc_prefix) {
        (
            &path_units[slash_unc_prefix.len()..],
            "\\\\".encode_utf16().collect(),
        )
    } else {
        (path_units, Vec::new())
    };
    append_windows_path_units(&mut regular_units, path_units);
    let regular_path = PathBuf::from(OsString::from_wide(&regular_units));
    let regular_units = regular_path.as_os_str().encode_wide().collect::<Vec<_>>();
    if regular_units.starts_with(&extended_prefix)
        || regular_units.starts_with(&slash_extended_prefix)
    {
        None
    } else {
        Some(regular_path)
    }
}

#[cfg(windows)]
fn append_windows_path_units(target: &mut Vec<u16>, source: &[u16]) {
    target.extend(normalize_windows_separators(source));
}

#[cfg(windows)]
fn normalize_windows_separators(path_units: &[u16]) -> Vec<u16> {
    path_units
        .iter()
        .map(|unit| {
            if *unit == b'/' as u16 {
                b'\\' as u16
            } else {
                *unit
            }
        })
        .collect()
}
async fn ensure_existing_path_inside(root: &Path, candidate: &Path) -> Result<()> {
    let relative = candidate.strip_prefix(root).map_err(|_| {
        DownloadError::InvalidDirectory("目录必须位于可执行文件同级 models 子目录内".to_string())
    })?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        match component {
            Component::Normal(name) => current.push(name),
            Component::CurDir => continue,
            _ => {
                return Err(DownloadError::InvalidDirectory(
                    "下载目录包含无效路径组件".to_string(),
                ));
            }
        }
        match tokio::fs::symlink_metadata(&current).await {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let resolved = tokio::fs::canonicalize(&current)
                    .await
                    .map_err(|error| directory_io("resolve_model_directory_link", error))?;
                if !resolved.starts_with(root) {
                    return Err(DownloadError::InvalidDirectory(
                        "目录符号链接指向可执行文件同级 models 子目录之外".to_string(),
                    ));
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(directory_io("inspect_model_directory", error));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/support/database_file_path.rs"]
mod database_file_path_tests;

#[cfg(test)]
#[path = "../tests/support/dir_norm.rs"]
mod dir_norm_tests;

pub(super) fn sanitize_filename(filename: &str) -> Result<String> {
    let sanitized = filename
        .chars()
        .filter(|character| {
            !character.is_control()
                && !matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
        })
        .collect::<String>();
    let sanitized = sanitized.trim_end_matches([' ', '.']);
    if sanitized.is_empty() || matches!(sanitized, "." | "..") {
        return Err(DownloadError::InvalidFilename);
    }

    let stem = sanitized.split('.').next().unwrap_or_default();
    let upper_stem = stem.to_ascii_uppercase();
    let reserved = matches!(
        upper_stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if reserved {
        return Ok(format!("_{sanitized}"));
    }
    Ok(sanitized.to_string())
}

fn is_non_public_address(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_non_public_ipv4(*address),
        IpAddr::V6(address) => is_non_public_ipv6(*address),
    }
}

fn is_non_public_ipv4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_broadcast()
        || address.is_unspecified()
        || address.is_multicast()
        || a == 0
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || a >= 240
}

fn is_non_public_ipv6(address: Ipv6Addr) -> bool {
    if let Some(ipv4) = address.to_ipv4_mapped() {
        return is_non_public_ipv4(ipv4);
    }
    let segments = address.segments();
    address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        || (segments[0] & 0xfe00) == 0xfc00
        || (segments[0] & 0xffc0) == 0xfe80
}

#[cfg(test)]
#[path = "../tests/support/url_utils.rs"]
mod url_utils_tests;
