//! 仅连接本资料目录拥有并通过内部凭据验证的本机服务。

use super::profile::{Profile, ServiceIdentity};
use anyhow::{bail, Context, Result};
use fs2::FileExt;
use std::{fs::OpenOptions, process::Stdio, time::Duration};

pub(super) async fn startup_lock(profile: &Profile) -> Result<std::fs::File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(profile.root.join("service-start.lock"))?;
    for _ in 0..120 {
        match file.try_lock_exclusive() {
            Ok(()) => return Ok(file),
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || (cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))) =>
            {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(error) => return Err(error.into()),
        }
    }
    bail!("本机服务正在启动，请稍后重试")
}

pub(super) fn client(profile: &Profile) -> Result<reqwest::Client> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        "x-internal-secret",
        reqwest::header::HeaderValue::from_str(&profile.secret("BURNCLOUD_INTERNAL_SECRET")?)?,
    );
    Ok(reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .default_headers(headers)
        .connect_timeout(Duration::from_secs(2))
        .build()?)
}

pub(super) async fn healthy(profile: &Profile, identity: &ServiceIdentity) -> bool {
    use hmac::{Hmac, Mac};
    if identity.port == 0 {
        return false;
    }
    let Ok(secret) = profile.secret("BURNCLOUD_INTERNAL_SECRET") else {
        return false;
    };
    let Ok(mut mac) = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    let nonce = hex::encode(rand::random::<[u8; 32]>());
    mac.update(nonce.as_bytes());
    let Ok(probe) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
    else {
        return false;
    };
    let Ok(mut response) = probe
        .get(format!(
            "http://127.0.0.1:{}/api/terminal/proof/{nonce}",
            identity.port
        ))
        .send()
        .await
    else {
        return false;
    };
    if !response.status().is_success() {
        return false;
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if bytes.len().saturating_add(chunk.len()) <= 64 => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(None) => break,
            _ => return false,
        }
    }
    let Ok(tag) = hex::decode(bytes) else {
        return false;
    };
    mac.verify_slice(&tag).is_ok()
}

pub(super) async fn connect_or_start(profile: &Profile) -> Result<(reqwest::Client, u16)> {
    let client = client(profile)?;
    if let Some(identity) = profile.identity()? {
        if healthy(profile, &identity).await {
            return Ok((client, identity.port));
        }
    }
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command
        .arg("__terminal_service")
        .arg("--data-dir")
        .arg(&profile.root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0000_0200 | 0x0000_0008);
    }
    let mut child = command.spawn().context("无法启动本机后台服务")?;
    for _ in 0..120 {
        if child.try_wait()?.is_some() {
            bail!("本机后台服务启动失败，请检查数据目录或是否已有其他实例");
        }
        if let Some(identity) = profile.identity()? {
            if healthy(profile, &identity).await {
                return Ok((client, identity.port));
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // 只终止本次由此处创建、仍未退出的子进程。
    child
        .kill()
        .context("本机后台启动超时，且无法停止本次启动的进程")?;
    child.wait().context("无法确认本次后台进程已经退出")?;
    bail!("本机后台服务启动超时")
}

pub(super) async fn stop(profile: &Profile) -> Result<()> {
    let Some(identity) = profile.identity()? else {
        profile.request_stop_before_start()?;
        println!("本机后台尚未完成启动，已记录停止请求。");
        return Ok(());
    };
    if !healthy(profile, &identity).await {
        profile.request_stop_before_start()?;
        println!("本机后台正在启动，已记录停止请求。");
        return Ok(());
    }
    profile.request_stop(&identity)?;
    for _ in 0..80 {
        if !healthy(profile, &identity).await {
            println!("本机后台已停止，模型文件和对话记录已保留。");
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!("已请求停止后台，但尚未确认停止")
}

pub(super) async fn wait_for_stop(profile: &Profile, identity: &ServiceIdentity) -> Result<()> {
    loop {
        if profile.stop_request()?.is_some_and(|stop| {
            (stop.instance_id.is_empty() && stop.port == 0)
                || (stop.instance_id == identity.instance_id && stop.port == identity.port)
        }) {
            profile.clear_stop_request()?;
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn a_fake_local_server_cannot_receive_the_internal_secret_or_pass_verification() {
        let directory = tempfile::tempdir().unwrap();
        let profile = Profile::new(Some(directory.path().join("profile"))).unwrap();
        std::fs::write(
            profile.root.join(".env"),
            "BURNCLOUD_INTERNAL_SECRET=test-only-secret\n",
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let identity = ServiceIdentity {
            instance_id: "test".into(),
            port: listener.local_addr().unwrap().port(),
        };
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 2048];
            let count = socket.read(&mut request).await.unwrap();
            let request = String::from_utf8_lossy(&request[..count]).to_lowercase();
            assert!(!request.contains("x-internal-secret"));
            assert!(!request.contains("test-only-secret"));
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: 64\r\n\r\n{}",
                        "0".repeat(64)
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        assert!(!healthy(&profile, &identity).await);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_stop_requested_before_start_is_consumed_without_waiting_for_the_start_lock() {
        let directory = tempfile::tempdir().unwrap();
        let profile = Profile::new(Some(directory.path().join("profile"))).unwrap();
        let identity = ServiceIdentity {
            instance_id: "started-after-stop".into(),
            port: 1234,
        };

        profile.request_stop_before_start().unwrap();
        wait_for_stop(&profile, &identity).await.unwrap();

        assert!(profile.stop_request().unwrap().is_none());
    }
}
