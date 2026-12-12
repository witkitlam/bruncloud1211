//! 分块 SSE 解码：保留跨网络块的 UTF-8 与多行事件。

use anyhow::{bail, Context, Result};
use serde::Deserialize;

#[derive(Default)]
pub(super) struct Decoder {
    pending: Vec<u8>,
    data: Vec<u8>,
    pub(super) done: bool,
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    error: Option<Failure>,
}
#[derive(Deserialize)]
struct Choice {
    delta: Delta,
}
#[derive(Deserialize)]
struct Delta {
    content: Option<String>,
    reasoning_content: Option<String>,
}
#[derive(Deserialize)]
struct Failure {
    message: Option<String>,
}

impl Decoder {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>> {
        self.pending.extend_from_slice(bytes);
        let mut output = Vec::new();
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let mut line = self.pending.drain(..=end).collect::<Vec<_>>();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() {
                if let Some(content) = self.finish_event()? {
                    output.push(content);
                }
            } else if let Some(data) = line.strip_prefix(b"data:") {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data
                    .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            }
            if self.data.len() > 1024 * 1024 {
                bail!("模型流式事件超过大小限制");
            }
        }
        if self.pending.len() > 1024 * 1024 {
            bail!("模型流式响应行超过大小限制");
        }
        Ok(output)
    }

    fn finish_event(&mut self) -> Result<Option<String>> {
        if self.data.is_empty() {
            return Ok(None);
        }
        if self.data == b"[DONE]" {
            self.done = true;
            self.data.clear();
            return Ok(None);
        }
        let chunk: Chunk = serde_json::from_slice(&self.data).context("模型流式响应格式无效")?;
        self.data.clear();
        if let Some(failure) = chunk.error {
            bail!(
                "模型返回错误：{}",
                failure.message.unwrap_or_else(|| "请求失败".into())
            );
        }
        Ok(chunk
            .choices
            .into_iter()
            .next()
            .and_then(|choice| choice.delta.content.or(choice.delta.reasoning_content)))
    }
}
