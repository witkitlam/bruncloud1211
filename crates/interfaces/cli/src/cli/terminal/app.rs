//! 终端入口：本进程持有监听端口，调用现有模型准备和 Router 接口。

use super::{
    conversation::{generate, TurnEnd},
    profile::{Message, Profile, Selection, ServiceIdentity},
    service,
};
use anyhow::{bail, Context, Result};
use burncloud_identity_token::{RouterToken, TokenService};
use serde_json::{json, Value};
use std::{io::Write, path::PathBuf, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader};

const MODEL: &str = "Qwen/Qwen3-4B-GGUF";
const SOURCE: &str = "hf-mirror";
const REVISION: &str = "main";

#[derive(Clone, serde::Deserialize)]
struct CatalogModel {
    id: String,
    name: String,
    model: String,
    source: String,
    revision: String,
    identity_status: String,
}

fn default_model() -> CatalogModel {
    CatalogModel {
        id: "qwen3-4b".into(),
        name: "Qwen3 4B".into(),
        model: MODEL.into(),
        source: SOURCE.into(),
        revision: REVISION.into(),
        identity_status: "verified".into(),
    }
}

fn search_catalog(models: &[CatalogModel], query: &str) -> Vec<CatalogModel> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    models
        .iter()
        .filter(|model| {
            model.identity_status == "verified"
                && [&model.id, &model.name, &model.model]
                    .iter()
                    .any(|value| value.to_lowercase().contains(&query))
                && [
                    &model.id,
                    &model.name,
                    &model.model,
                    &model.source,
                    &model.revision,
                ]
                .iter()
                .all(|value| {
                    !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
                })
        })
        .take(20)
        .cloned()
        .collect()
}

async fn choose_model(
    client: &reqwest::Client,
    base: &str,
    lines: &mut tokio::io::Lines<BufReader<tokio::io::Stdin>>,
) -> Result<Option<CatalogModel>> {
    println!("BurnCloud 终端\n1. Qwen3 4B（推荐测试模型）\n2. 搜索模型目录\n输入 q 退出。");
    loop {
        print!("选择模型 > ");
        std::io::stdout().flush()?;
        let Some(input) = lines.next_line().await? else {
            return Ok(None);
        };
        match input.trim() {
            "q" | "quit" | "exit" => return Ok(None),
            "1" => return Ok(Some(default_model())),
            "2" => {
                let models: Vec<CatalogModel> = client
                    .get(format!("{base}/api/models/presets"))
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await
                    .context("无法读取模型目录")?;
                loop {
                    print!("输入模型名称搜索（输入 q 返回）> ");
                    std::io::stdout().flush()?;
                    let Some(query) = lines.next_line().await? else {
                        return Ok(None);
                    };
                    if query.trim() == "q" {
                        break;
                    }
                    let matches = search_catalog(&models, &query);
                    if matches.is_empty() {
                        println!("没有找到已确认身份的模型，请换个名称。");
                        continue;
                    }
                    for (index, model) in matches.iter().enumerate() {
                        println!("{}. {}（{}）", index + 1, model.name, model.model);
                    }
                    println!("最多显示 20 条；输入编号选择，输入其他内容重新搜索。");
                    print!("选择编号 > ");
                    std::io::stdout().flush()?;
                    let Some(input) = lines.next_line().await? else {
                        return Ok(None);
                    };
                    if let Some(model) = input
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|n| n.checked_sub(1))
                        .and_then(|n| matches.get(n))
                    {
                        return Ok(Some(model.clone()));
                    }
                }
            }
            _ => println!("请输入 1、2 或 q。"),
        }
    }
}

pub(crate) async fn run(data_dir: Option<PathBuf>) -> Result<()> {
    let profile = Profile::new(data_dir)?;
    let lock = service::startup_lock(&profile).await?;
    configure_local_service(&profile)?;
    let (client, port) = service::connect_or_start(&profile).await?;
    drop(lock);
    let base = format!("http://127.0.0.1:{port}");
    let credential = create_temporary_credential().await?;
    let result = interactive(&client, &base, port, &profile, &credential).await;
    let db = burncloud_database::Database::new().await?;
    TokenService::delete(&db, &credential)
        .await
        .context("回收本次本机凭据失败")?;
    result
}

/// 在现有本机模型服务上打开图形客户端，并在窗口关闭时回收临时 API 凭据。
#[cfg(all(feature = "desktop", any(windows, target_os = "macos")))]
pub(crate) async fn run_gui(data_dir: Option<PathBuf>) -> Result<()> {
    let profile = Profile::new(data_dir)?;
    let lock = service::startup_lock(&profile).await?;
    configure_local_service(&profile)?;
    let selection = profile.selection()?;
    let (_, port) = service::connect_or_start(&profile).await?;
    drop(lock);

    let credential = create_temporary_credential().await?;
    std::env::set_var("BURNCLOUD_SERVER_URL", format!("http://127.0.0.1:{port}"));
    std::env::set_var("BURNCLOUD_API_TOKEN", &credential);
    if let Some(selection) = selection {
        let preference = serde_json::json!({
            "name": selection.name,
            "preset_id": null,
            "model": selection.model,
            "source": selection.source,
            "revision": selection.revision,
            "variant_id": selection.variant_id,
            "checksum": selection.checksum,
            "deployment_task_id": (!selection.task_id.trim().is_empty())
                .then_some(selection.task_id),
            "restore_attempted": false,
            "user_cancelled": selection.stopped,
        });
        std::env::set_var(
            "BURNCLOUD_TERMINAL_MODEL_PREFERENCE",
            serde_json::to_string(&preference).context("本机模型偏好序列化失败")?,
        );
    } else {
        std::env::remove_var("BURNCLOUD_TERMINAL_MODEL_PREFERENCE");
    }
    println!("本机模型服务已连接，正在打开 BurnCloud 图形客户端。关闭窗口后会回收临时访问凭据。");
    burncloud_client::launch_gui_with_tray();

    let db = burncloud_database::Database::new().await?;
    TokenService::delete(&db, &credential)
        .await
        .context("回收图形客户端临时凭据失败")?;
    Ok(())
}

/// 非桌面构建不能启动本机图形客户端。
#[cfg(not(all(feature = "desktop", any(windows, target_os = "macos"))))]
pub(crate) async fn run_gui(_data_dir: Option<PathBuf>) -> Result<()> {
    bail!("本机图形客户端仅支持 Windows 和 macOS");
}

pub(crate) async fn stop_service(data_dir: Option<PathBuf>) -> Result<()> {
    let profile = Profile::new(data_dir)?;
    service::stop(&profile).await
}

pub(crate) async fn run_service(data_dir: Option<PathBuf>) -> Result<()> {
    let profile = Profile::new(data_dir)?;
    configure_local_service(&profile)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let identity = ServiceIdentity {
        instance_id: hex::encode(rand::random::<[u8; 16]>()),
        port,
    };
    let mut server = tokio::spawn(burncloud_server::start_terminal_server_on_listener(
        listener,
    ));
    let mut ready = false;
    for _ in 0..100 {
        if server.is_finished() {
            return server.await.context("本机服务任务失败")?;
        }
        if service::healthy(&profile, &identity).await {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    if !ready {
        server.abort();
        bail!("本机服务启动超时");
    }
    profile.save_identity(&identity)?;
    tokio::select! {
        result = &mut server => result.context("本机服务任务失败")?,
        result = service::wait_for_stop(&profile, &identity) => {
            server.abort();
            drop(server.await);
            result
        },
    }
}

fn configure_local_service(profile: &Profile) -> Result<()> {
    std::env::set_var("BURNCLOUD_TERMINAL_CONTEXT_SIZE", "4096");
    std::env::set_var("BURNCLOUD_NODE_MODEL_SLOTS", "1");
    std::env::set_var("BURNCLOUD_LOCAL_ROUTE_MAX_CONCURRENCY", "1");
    let path = profile.root.join(".env");
    if !path.exists() {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path).context("无法创建本机服务配置")?;
        for name in ["MASTER_KEY", "JWT_SECRET", "BURNCLOUD_INTERNAL_SECRET"] {
            let bytes: [u8; 32] = rand::random();
            writeln!(file, "{name}={}", hex::encode(bytes))?;
        }
        file.sync_all()?;
    }
    for name in ["MASTER_KEY", "JWT_SECRET", "BURNCLOUD_INTERNAL_SECRET"] {
        std::env::set_var(name, profile.secret(name)?);
    }
    std::env::set_var(
        "BURNCLOUD_TERMINAL_API_KEY",
        load_or_create_terminal_api_key(profile)?,
    );
    let database = profile
        .root
        .join("terminal.sqlite")
        .to_string_lossy()
        .replace('\\', "/");
    std::env::set_var(
        "BURNCLOUD_DATABASE_URL",
        burncloud_database::sqlite_url(&database, cfg!(windows), true),
    );
    Ok(())
}

pub(super) fn configure_local_runtime_auth() -> Result<()> {
    let profile = Profile::new(None)?;
    let api_key = load_or_create_terminal_api_key(&profile)?;
    std::env::set_var("BURNCLOUD_TERMINAL_API_KEY", api_key);
    Ok(())
}

pub(super) fn load_or_create_terminal_api_key(profile: &Profile) -> Result<String> {
    use std::fs::OpenOptions;
    use std::io::Read;

    let path = profile.root.join("runtime-api-key");
    if let Ok(metadata) = std::fs::symlink_metadata(&path) {
        if !metadata.file_type().is_file() || metadata.len() > 128 {
            bail!("本机模型认证文件无效");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        let file = std::fs::File::open(&path)?;
        let mut bytes = Vec::with_capacity(128);
        file.take(129).read_to_end(&mut bytes)?;
        if bytes.len() > 128 {
            bail!("本机模型认证文件无效");
        }
        let key = String::from_utf8(bytes).context("本机模型认证文件格式无效")?;
        let key = key.trim();
        if hex::decode(key).map_or(true, |decoded| decoded.len() != 32) {
            bail!("本机模型认证文件格式无效");
        }
        return Ok(key.to_string());
    }

    let key = hex::encode(rand::random::<[u8; 32]>());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(mut file) => {
            writeln!(file, "{key}")?;
            file.sync_all()?;
            Ok(key)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            load_or_create_terminal_api_key(profile)
        }
        Err(error) => Err(error).context("无法创建本机模型认证文件"),
    }
}

async fn create_temporary_credential() -> Result<String> {
    let db = burncloud_database::Database::new().await?;
    let bytes: [u8; 32] = rand::random();
    let credential = format!("sk-{}", hex::encode(bytes));
    let record = RouterToken {
        token: credential.clone(),
        user_id: "demo-user".into(),
        status: "active".into(),
        quota_limit: -1,
        used_quota: 0,
        expired_time: -1,
        accessed_time: 0,
        key_version: 1,
        old_key_hash: None,
        old_key_expires_at: 0,
        ip_whitelist: None,
        key_prefix: "sk-".into(),
        created_at: 0,
        last_rotated_at: 0,
    };
    TokenService::create(&db, &record)
        .await
        .context("无法创建本机临时访问凭据")?;
    Ok(credential)
}

async fn interactive(
    client: &reqwest::Client,
    base: &str,
    port: u16,
    profile: &Profile,
    credential: &str,
) -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let Some(model) = choose_model(client, base, &mut lines).await? else {
        return Ok(());
    };
    let lock = service::startup_lock(profile).await?;
    let selection = prepare(client, base, profile, &model, &mut lines).await?;
    drop(lock);
    let route = selection
        .route_model_id
        .context("模型已准备，但尚未连接到路由")?;
    println!("模型已就绪。输入消息开始对话；输入 /exit 退出，生成中按 Ctrl+C 中断。\n退出聊天后模型仍在后台运行；需要释放内存时运行 burncloud terminal --stop（如指定过 --data-dir，停止时也需使用相同目录）。\n");
    loop {
        print!("你 > ");
        std::io::stdout().flush()?;
        let Some(line) = lines.next_line().await? else {
            break;
        };
        let prompt = line.trim();
        if matches!(prompt, "/exit" | "/quit") {
            break;
        }
        if prompt.is_empty() {
            continue;
        }
        if prompt.len() > 4096 {
            println!("输入过长，请控制在 4096 字节以内后重试。");
            continue;
        }
        let user = Message {
            role: "user".into(),
            content: prompt.into(),
        };
        let mut history = profile.recent_messages(&selection.model)?;
        history.push(user.clone());
        profile.append_message(&selection.model, &user, true)?;
        print!("模型 > ");
        std::io::stdout().flush()?;
        let turn = generate(
            port,
            &route,
            credential,
            &history,
            async {
                drop(tokio::signal::ctrl_c().await);
            },
            |part| {
                print!("{part}");
                std::io::stdout().flush()?;
                Ok(())
            },
        )
        .await;
        let turn = match turn {
            Ok(turn) => turn,
            Err(error) => {
                println!("\n本次回答未完成：{error}。");
                profile.append_message(
                    &selection.model,
                    &Message {
                        role: "assistant".into(),
                        content: String::new(),
                    },
                    false,
                )?;
                continue;
            }
        };
        println!();
        let completed = matches!(turn.end, TurnEnd::Completed);
        profile.append_message(
            &selection.model,
            &Message {
                role: "assistant".into(),
                content: turn.text,
            },
            completed,
        )?;
        match turn.end {
            TurnEnd::Cancelled => println!("已中断本次回答。"),
            TurnEnd::Interrupted(reason) => println!("回答中断：{reason}"),
            TurnEnd::Completed => {}
        }
    }
    Ok(())
}

#[expect(
    clippy::disallowed_types,
    reason = "此处是现有 HTTP 接口的 JSON 协议边界"
)]
async fn response_json(response: reqwest::Response) -> Result<Value> {
    let status = response.status();
    let body: Value = response.json().await.context("本机服务返回格式无效")?;
    if !status.is_success() || body["success"] == false {
        bail!(
            "{}",
            body["error"]["message"]
                .as_str()
                .unwrap_or("本机服务请求失败")
        );
    }
    Ok(body)
}

async fn prepare(
    client: &reqwest::Client,
    base: &str,
    profile: &Profile,
    model: &CatalogModel,
    lines: &mut tokio::io::Lines<BufReader<tokio::io::Stdin>>,
) -> Result<Selection> {
    let saved = profile.selection()?;
    if let Some(other) = saved.as_ref().filter(|s| {
        !s.stopped
            && !s.task_id.is_empty()
            && (s.model != model.model || s.source != model.source || s.revision != model.revision)
    }) {
        let response = client
            .get(format!(
                "{base}/api/node/models/deployments/{}",
                other.task_id
            ))
            .send()
            .await
            .context("无法确认当前模型状态")?;
        if response.status() != reqwest::StatusCode::NOT_FOUND {
            let task = response_json(response).await?;
            if !matches!(
                recovery_decision(&task["data"], other)?,
                RecoveryDecision::Restart
            ) {
                bail!("已有其他模型正在运行或准备。请先运行 burncloud terminal --stop 释放资源，再选择新模型；如指定过 --data-dir，停止时也需使用相同目录");
            }
        }
    }
    let previous = saved.filter(|s| {
        s.model == model.model
            && s.source == model.source
            && s.revision == model.revision
            && !s.stopped
    });
    let mut selection = if let Some(existing) = previous {
        existing
    } else {
        resolve_selection(client, base, model, lines).await?
    };
    if !selection.task_id.is_empty() {
        let response = client
            .get(format!(
                "{base}/api/node/models/deployments/{}",
                selection.task_id
            ))
            .send()
            .await
            .context("无法确认已有模型的运行状态")?;
        if response.status() != reqwest::StatusCode::NOT_FOUND {
            let task = response_json(response).await?;
            match recovery_decision(&task["data"], &selection)? {
                RecoveryDecision::Ready(route) => {
                    selection.route_model_id = Some(route);
                    println!("已连接正在运行的模型。");
                    return Ok(selection);
                }
                RecoveryDecision::Preparing => {
                    println!("模型正在准备，继续等待现有任务……");
                    return wait_for_preparation(client, base, profile, selection).await;
                }
                RecoveryDecision::RouteUnavailable => {
                    bail!("模型仍在运行，但路由尚不可用；请稍后重试，未重新启动模型")
                }
                RecoveryDecision::RestoreLocal => {
                    println!("正在恢复已下载的模型服务……");
                    let restored = response_json(
                        client
                            .post(format!(
                                "{base}/api/node/models/deployments/{}/restore",
                                selection.task_id
                            ))
                            .send()
                            .await
                            .context("无法恢复已下载的模型")?,
                    )
                    .await?;
                    match recovery_decision(&restored["data"], &selection)? {
                        RecoveryDecision::Ready(route) => {
                            selection.route_model_id = Some(route);
                            println!("已恢复已下载的模型服务。");
                            return Ok(selection);
                        }
                        _ => bail!("已下载模型未能恢复为可用服务；原模型文件仍保留"),
                    }
                }
                RecoveryDecision::Restart => {}
            }
        }
    }
    println!("正在检查和准备模型；如果文件缺失，需要联网下载……");
    let submitted = response_json(client.post(format!("{base}/api/node/models/deployments"))
        .json(&json!({"model":selection.model,"source":selection.source,"revision":selection.revision,
            "variant_id":selection.variant_id,"checksum":selection.checksum,"backend":"auto"}))
        .send().await?).await?;
    selection.task_id = submitted["data"]["task_id"]
        .as_str()
        .context("部署任务编号缺失")?
        .into();
    profile.save_selection(&selection)?;
    wait_for_preparation(client, base, profile, selection).await
}

enum RecoveryDecision {
    Ready(String),
    Preparing,
    RouteUnavailable,
    RestoreLocal,
    Restart,
}

#[expect(clippy::disallowed_types, reason = "此处校验已有部署接口返回的 JSON")]
fn recovery_decision(data: &Value, selection: &Selection) -> Result<RecoveryDecision> {
    for (key, expected) in [
        ("model", &selection.model),
        ("source", &selection.source),
        ("revision", &selection.revision),
        ("variant_id", &selection.variant_id),
        ("checksum", &selection.checksum),
    ] {
        if data[key].as_str() != Some(expected.as_str()) {
            bail!("已有任务与保存的模型身份不一致，已停止恢复");
        }
    }
    if data["ready_to_chat"] == true {
        let route = data["deployment"]["model_id"]
            .as_str()
            .filter(|value| {
                !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
            })
            .context("已运行模型的路由身份无效")?;
        return Ok(RecoveryDecision::Ready(route.to_string()));
    }
    if matches!(data["status"].as_str(), Some("queued" | "running")) {
        return Ok(RecoveryDecision::Preparing);
    }
    if data["deployment"]["process_ready"] == true {
        return Ok(RecoveryDecision::RouteUnavailable);
    }
    if data["status"] == "succeeded"
        && data["model_download"]["status"] == "succeeded"
        && data["deployment"]["model_id"].is_string()
    {
        return Ok(RecoveryDecision::RestoreLocal);
    }
    Ok(RecoveryDecision::Restart)
}

async fn wait_for_preparation(
    client: &reqwest::Client,
    base: &str,
    profile: &Profile,
    mut selection: Selection,
) -> Result<Selection> {
    let mut last_progress = String::new();
    loop {
        let task = response_json(
            client
                .get(format!(
                    "{base}/api/node/models/deployments/{}",
                    selection.task_id
                ))
                .send()
                .await?,
        )
        .await?;
        let data = &task["data"];
        if data["ready_to_chat"] == true {
            selection.route_model_id = Some(
                data["deployment"]["model_id"]
                    .as_str()
                    .context("模型路由身份缺失")?
                    .into(),
            );
            profile.save_selection(&selection)?;
            return Ok(selection);
        }
        if matches!(
            data["status"].as_str(),
            Some("failed" | "cancelled" | "interrupted")
        ) {
            bail!(
                "模型准备未完成：{}",
                data["error"]["message"].as_str().unwrap_or("任务已停止")
            );
        }
        let stage = stage_label(data["stage"].as_str().unwrap_or(""));
        let completed = data["model_download"]["completed_bytes"]
            .as_u64()
            .unwrap_or(0);
        let total = data["model_download"]["total_bytes"].as_u64().unwrap_or(0);
        let progress = if stage == "检查或下载模型" && total > 0 {
            format!("{stage}：{}%", completed.saturating_mul(100) / total)
        } else {
            stage.to_string()
        };
        if progress != last_progress {
            println!("{progress}");
            last_progress = progress;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(1)) => {},
            _ = tokio::signal::ctrl_c() => {
                response_json(client.delete(format!("{base}/api/node/models/deployments/{}", selection.task_id)).send().await?).await
                    .context("取消请求未被服务接受")?;
                println!("已请求取消，等待下载和部署任务停止……");
                for _ in 0..30 {
                    let task = response_json(client.get(format!("{base}/api/node/models/deployments/{}", selection.task_id)).send().await?).await?;
                    if task["data"]["status"].as_str() == Some("cancelled") { selection.stopped = true; profile.save_selection(&selection)?; bail!("模型准备已取消"); }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                bail!("取消请求已发送，但任务停止状态尚未确认");
            }
        }
    }
}

async fn resolve_selection(
    client: &reqwest::Client,
    base: &str,
    model: &CatalogModel,
    lines: &mut tokio::io::Lines<BufReader<tokio::io::Stdin>>,
) -> Result<Selection> {
    println!("正在检测硬件并解析模型……");
    let resolved = response_json(client.post(format!("{base}/api/node/models/resolve"))
            .json(&json!({"model": model.model, "source": model.source, "revision": model.revision, "preset_id": model.id}))
            .send().await?).await?;
    let candidates = resolved["data"]["candidates"]
        .as_array()
        .context("没有找到适合本机的模型")?;
    let candidate = if model.id == "qwen3-4b" {
        candidates
            .iter()
            .find(|c| {
                c["variant_id"]
                    .as_str()
                    .is_some_and(|s| s.ends_with("Q4_K_M.gguf"))
            })
            .context("没有找到适合本机的 Qwen3 4B Q4_K_M 模型")?
    } else {
        if candidates.is_empty() {
            bail!("没有找到适合本机的模型文件");
        }
        for (i, candidate) in candidates.iter().enumerate() {
            let label = candidate["variant_id"]
                .as_str()
                .filter(|s| s.len() <= 512 && !s.chars().any(char::is_control))
                .unwrap_or("未知版本");
            println!(
                "{}. {}（约 {:.2} GiB）",
                i + 1,
                label,
                candidate["disk_size_bytes"].as_u64().unwrap_or(0) as f64 / 1_073_741_824.0
            );
        }
        print!("选择模型文件编号 > ");
        std::io::stdout().flush()?;
        let input = lines.next_line().await?.context("未选择模型文件")?;
        let index = input
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .context("模型文件编号无效")?;
        candidates.get(index).context("模型文件编号无效")?
    };
    Ok(Selection {
        name: model.name.clone(),
        model: model.model.clone(),
        source: model.source.clone(),
        revision: model.revision.clone(),
        variant_id: candidate["variant_id"]
            .as_str()
            .context("模型版本无效")?
            .into(),
        checksum: candidate["checksum"]
            .as_str()
            .context("模型校验信息缺失")?
            .into(),
        task_id: String::new(),
        route_model_id: None,
        stopped: false,
    })
}

fn stage_label(stage: &str) -> &'static str {
    match stage {
        "preflight" => "检查运行条件",
        "downloading_model" => "检查或下载模型",
        "verifying" => "校验模型文件",
        "preparing_runtime" => "准备运行环境",
        "starting" => "启动模型",
        "health_checking" => "确认模型运行状态",
        "attaching_route" => "连接路由",
        _ => "准备模型",
    }
}

#[cfg(test)]
mod tests {
    use super::{default_model, recovery_decision, search_catalog, RecoveryDecision, Selection};

    #[test]
    fn catalog_search_only_returns_verified_matching_entries() {
        let verified = default_model();
        let mut pending = verified.clone();
        pending.identity_status = "pending_validation".into();
        let mut unsafe_name = verified.clone();
        unsafe_name.name = "Qwen\u{1b}[2J".into();
        let models = vec![verified, pending, unsafe_name];
        assert_eq!(search_catalog(&models, "qWen").len(), 1);
        assert!(search_catalog(&models, "").is_empty());
        assert!(search_catalog(&models, "unmatched").is_empty());
    }

    #[test]
    fn recovery_reuses_only_matching_healthy_model_and_does_not_restart_live_model_with_bad_route()
    {
        let selection = Selection {
            name: "test".into(),
            model: "org/model".into(),
            source: "hf-mirror".into(),
            revision: "main".into(),
            variant_id: "file.gguf".into(),
            checksum: "sha256:test".into(),
            task_id: "task".into(),
            route_model_id: None,
            stopped: false,
        };
        let mut data = serde_json::json!({"model":"org/model", "source":"hf-mirror", "revision":"main", "variant_id":"file.gguf", "checksum":"sha256:test", "status":"succeeded", "model_download":{"status":"succeeded"}, "ready_to_chat":true, "deployment":{"model_id":"model", "process_ready":true}});
        assert!(
            matches!(recovery_decision(&data, &selection).unwrap(), RecoveryDecision::Ready(route) if route == "model")
        );
        data["ready_to_chat"] = false.into();
        assert!(matches!(
            recovery_decision(&data, &selection).unwrap(),
            RecoveryDecision::RouteUnavailable
        ));
        data["deployment"]["process_ready"] = false.into();
        assert!(matches!(
            recovery_decision(&data, &selection).unwrap(),
            RecoveryDecision::RestoreLocal
        ));
        data["checksum"] = "wrong".into();
        assert!(recovery_decision(&data, &selection).is_err());
    }
}
