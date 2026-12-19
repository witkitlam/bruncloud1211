mod app;
mod conversation;
mod profile;
mod service;
mod stream;

pub(crate) use app::{run, run_gui, run_service, stop_service};

/// 为桌面内置服务配置本机模型认证，不输出或传递密钥内容。
pub(crate) fn configure_local_runtime_auth() -> anyhow::Result<()> {
    app::configure_local_runtime_auth()
}

#[cfg(test)]
mod tests;
