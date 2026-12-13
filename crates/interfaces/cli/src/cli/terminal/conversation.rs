//! 使用本机 Router 接收流式回答，保留中断时已接收的内容。

use super::{profile::Message, stream::Decoder};
use anyhow::{bail, Context, Result};
use std::{future::Future, time::Duration};

const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

pub(super) enum TurnEnd {
    Completed,
    Cancelled,
    Interrupted(String),
}

pub(super) struct Turn {
    pub(super) text: String,
    pub(super) end: TurnEnd,
}

/// 判断当前模型是否为已验证的 Qwen3 4B 终端模型。
pub(super) fn should_disable_thinking(model: &str) -> bool {
    model.eq_ignore_ascii_case("Qwen3-4B-GGUF")
}

pub(super) async fn generate<F, W>(
    port: u16,
    model: &str,
    credential: &str,
    messages: &[Message],
    cancel: F,
    mut output: W,
) -> Result<Turn>
where
    F: Future<Output = ()>,
    W: FnMut(&str) -> Result<()>,
{
    if port == 0 || model.trim().is_empty() || credential.is_empty() || messages.is_empty() {
        bail!("对话所需的本机服务、模型或消息不完整");
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()
        .context("无法创建本机连接")?;
    let mut payload = serde_json::json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "max_tokens": 1024
    });
    if should_disable_thinking(model) {
        payload["chat_template_kwargs"] = serde_json::json!({"enable_thinking": false});
    }
    tokio::pin!(cancel);
    let mut attempts = 0;
    let mut response = loop {
        let request = client
            .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
            .bearer_auth(credential)
            .json(&payload)
            .send();
        let response = tokio::select! {
            () = &mut cancel => return Ok(Turn { text: String::new(), end: TurnEnd::Cancelled }),
            response = tokio::time::timeout(Duration::from_secs(120), request) => {
                response.context("等待模型响应超时")?.context("无法连接本机模型服务")?
            }
        };
        if response.status().is_success() {
            break response;
        }
        if response.status() != reqwest::StatusCode::SERVICE_UNAVAILABLE {
            bail!("模型请求失败（HTTP {}）", response.status().as_u16());
        }
        let busy = tokio::select! {
            () = &mut cancel => return Ok(Turn { text: String::new(), end: TurnEnd::Cancelled }),
            result = tokio::time::timeout(Duration::from_secs(2), local_model_busy(response)) => result.unwrap_or(false),
        };
        if !busy || attempts >= 10 {
            bail!("本机服务暂时无法处理请求，请稍等片刻后重试");
        }
        attempts += 1;
        tokio::select! {
            () = &mut cancel => return Ok(Turn { text: String::new(), end: TurnEnd::Cancelled }),
            () = tokio::time::sleep(Duration::from_millis(500)) => {},
        }
    };
    let mut decoder = Decoder::default();
    let mut text = String::new();
    loop {
        let next = tokio::select! {
            () = &mut cancel => return Ok(Turn { text, end: TurnEnd::Cancelled }),
            chunk = tokio::time::timeout(Duration::from_secs(120), response.chunk()) => chunk,
        };
        let bytes = match next {
            Ok(Ok(Some(bytes))) => bytes,
            Ok(Ok(None)) => {
                return Ok(Turn {
                    text,
                    end: TurnEnd::Interrupted("模型连接提前结束".into()),
                })
            }
            Ok(Err(_)) => {
                return Ok(Turn {
                    text,
                    end: TurnEnd::Interrupted("模型连接中断".into()),
                })
            }
            Err(_) => {
                return Ok(Turn {
                    text,
                    end: TurnEnd::Interrupted("等待模型输出超时".into()),
                })
            }
        };
        let parts = match decoder.push(&bytes) {
            Ok(parts) => parts,
            Err(_) => {
                return Ok(Turn {
                    text,
                    end: TurnEnd::Interrupted("模型返回的数据格式无效".into()),
                })
            }
        };
        for part in parts {
            if text.len().saturating_add(part.len()) > MAX_RESPONSE_BYTES {
                return Ok(Turn {
                    text,
                    end: TurnEnd::Interrupted("模型输出超过大小限制".into()),
                });
            }
            output(&part)?;
            text.push_str(&part);
        }
        if decoder.done {
            return Ok(Turn {
                text,
                end: TurnEnd::Completed,
            });
        }
    }
}

async fn local_model_busy(mut response: reqwest::Response) -> bool {
    #[derive(serde::Deserialize)]
    struct ErrorEnvelope {
        error: ErrorCode,
    }
    #[derive(serde::Deserialize)]
    struct ErrorCode {
        code: String,
    }
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if body.len().saturating_add(chunk.len()) <= 8192 => {
                body.extend_from_slice(&chunk)
            }
            Ok(None) => break,
            _ => return false,
        }
    }
    serde_json::from_slice::<ErrorEnvelope>(&body)
        .is_ok_and(|envelope| envelope.error.code == "local_model_busy")
}
