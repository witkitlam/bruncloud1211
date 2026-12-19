//! 用户数据、当前模型和会话记录；与启动目录、Ollama 和旧桌面状态隔离。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub(super) struct Profile {
    pub(super) root: PathBuf,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ServiceIdentity {
    pub(super) instance_id: String,
    pub(super) port: u16,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Selection {
    pub(super) name: String,
    pub(super) model: String,
    pub(super) source: String,
    pub(super) revision: String,
    pub(super) variant_id: String,
    pub(super) checksum: String,
    pub(super) task_id: String,
    pub(super) route_model_id: Option<String>,
    #[serde(default)]
    pub(super) stopped: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Message {
    pub(super) role: String,
    pub(super) content: String,
}

#[derive(Serialize, Deserialize)]
struct HistoryEntry {
    model: String,
    role: String,
    content: String,
    completed: bool,
}

impl Profile {
    pub(super) fn new(requested: Option<PathBuf>) -> Result<Self> {
        let root = match requested {
            Some(path) if path.is_absolute() => path,
            Some(path) => std::env::current_dir()?.join(path),
            None => dirs::data_local_dir()
                .context("无法找到用户数据目录，请指定 --data-dir")?
                .join("BurnCloud")
                .join("terminal"),
        };
        if root.parent().is_none() {
            bail!("数据目录不能是文件系统根目录");
        }
        fs::create_dir_all(&root).context("无法创建终端数据目录")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self {
            root: root.canonicalize()?,
        })
    }

    pub(super) fn identity(&self) -> Result<Option<ServiceIdentity>> {
        read_json(&self.root.join("service.json"))
    }

    pub(super) fn save_identity(&self, value: &ServiceIdentity) -> Result<()> {
        self.write_json("service.json", value)
    }

    pub(super) fn stop_request(&self) -> Result<Option<ServiceIdentity>> {
        read_json(&self.root.join("stop-request.json"))
    }

    pub(super) fn request_stop(&self, value: &ServiceIdentity) -> Result<()> {
        self.write_json("stop-request.json", value)
    }

    pub(super) fn request_stop_before_start(&self) -> Result<()> {
        self.request_stop(&ServiceIdentity {
            instance_id: String::new(),
            port: 0,
        })
    }

    pub(super) fn clear_stop_request(&self) -> Result<()> {
        match fs::remove_file(self.root.join("stop-request.json")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn selection(&self) -> Result<Option<Selection>> {
        read_json(&self.root.join("selection.json"))
    }

    pub(super) fn save_selection(&self, value: &Selection) -> Result<()> {
        self.write_json("selection.json", value)
    }

    fn write_json(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(value)?;
        let mut temporary = tempfile::NamedTempFile::new_in(&self.root)?;
        temporary.write_all(&bytes)?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(self.root.join(name))
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub(super) fn append_message(
        &self,
        model: &str,
        message: &Message,
        completed: bool,
    ) -> Result<()> {
        let entry = HistoryEntry {
            model: model.to_string(),
            role: message.role.clone(),
            content: message.content.clone(),
            completed,
        };
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("history.jsonl"))?;
        serde_json::to_writer(&mut file, &entry)?;
        file.write_all(b"\n")?;
        file.sync_data()?;
        Ok(())
    }

    pub(super) fn recent_messages(&self, model: &str) -> Result<Vec<Message>> {
        let file = match fs::File::open(self.root.join("history.jsonl")) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut reader = BufReader::new(file);
        let mut recent = VecDeque::new();
        let mut pending_user = None;
        loop {
            let mut line = Vec::new();
            // 每次只读取一条有界记录；完整历史继续留在磁盘。
            let count =
                std::io::Read::take(&mut reader, 1024 * 1024).read_until(b'\n', &mut line)?;
            if count == 0 {
                break;
            }
            if !line.ends_with(b"\n") {
                bail!("对话记录损坏或单条记录过大，原文件已保留");
            }
            let entry: HistoryEntry =
                serde_json::from_slice(&line).context("无法解析对话记录，原文件已保留")?;
            if entry.model != model {
                continue;
            }
            match (entry.role.as_str(), entry.completed) {
                ("user", true) => {
                    pending_user = Some(Message {
                        role: entry.role,
                        content: entry.content,
                    })
                }
                ("assistant", true) => {
                    if let Some(user) = pending_user.take() {
                        recent.push_back(user);
                        recent.push_back(Message {
                            role: entry.role,
                            content: entry.content,
                        });
                        while recent.len() > 12 {
                            recent.pop_front();
                            recent.pop_front();
                        }
                        while recent
                            .iter()
                            .map(|message| message.content.len())
                            .sum::<usize>()
                            > 4096
                        {
                            recent.pop_front();
                            recent.pop_front();
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(recent.into_iter().collect())
    }

    pub(super) fn secret(&self, name: &str) -> Result<String> {
        let entries = dotenvy::from_path_iter(self.root.join(".env"))
            .context("本机后台凭据尚未准备，请重新启动")?;
        for item in entries {
            let (key, value) = item.context("本机后台配置格式错误")?;
            if key == name && !value.is_empty() {
                return Ok(value);
            }
        }
        bail!("本机后台凭据不完整，请重新启动")
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(64 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 64 * 1024 {
        bail!("终端状态记录超过大小限制");
    }
    Ok(Some(
        serde_json::from_slice(&bytes).context("终端状态记录无效，文件已保留")?,
    ))
}
