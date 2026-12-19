//! 测试跨平台终端的数据记录与真实传输格式边界。

use super::{
    conversation::{generate, TurnEnd},
    profile::{Message, Profile},
    stream::Decoder,
};

#[test]
fn history_context_has_a_byte_limit_and_keeps_complete_recent_pairs() {
    let directory = tempfile::tempdir().unwrap();
    let profile = Profile::new(Some(directory.path().join("profile"))).unwrap();
    for (role, content) in [
        ("user", "a".repeat(2000)),
        ("assistant", "b".repeat(2000)),
        ("user", "c".repeat(1200)),
        ("assistant", "d".repeat(1200)),
    ] {
        profile
            .append_message(
                "model-a",
                &Message {
                    role: role.into(),
                    content,
                },
                true,
            )
            .unwrap();
    }
    let history = profile.recent_messages("model-a").unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].role, "user");
    assert_eq!(history[1].role, "assistant");
    assert_eq!(
        history
            .iter()
            .map(|message| message.content.len())
            .sum::<usize>(),
        2400
    );
}

#[test]
fn runtime_api_key_is_persisted_with_private_permissions_and_reused() {
    let directory = tempfile::tempdir().unwrap();
    let profile = Profile::new(Some(directory.path().join("profile"))).unwrap();

    let key = super::app::load_or_create_terminal_api_key(&profile).unwrap();
    let reused = super::app::load_or_create_terminal_api_key(&profile).unwrap();
    assert_eq!(key.len(), 64);
    assert!(key.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(key == reused);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = profile.root.join("runtime-api-key");
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[tokio::test]
async fn conversation_streams_a_real_http_response() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("测试端口：{e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("测试地址：{e}"))
        .port();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener
            .accept()
            .await
            .unwrap_or_else(|e| panic!("连接：{e}"));
        let mut request = [0; 4096];
        let bytes_read = socket
            .read(&mut request)
            .await
            .unwrap_or_else(|e| panic!("读取：{e}"));
        assert!(bytes_read > 0);
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\ndata: [DONE]\n\n";
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        socket
            .write_all(header.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("响应头：{e}"));
        socket
            .write_all(body.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("响应体：{e}"));
    });
    let mut output = String::new();
    let messages = [Message {
        role: "user".into(),
        content: "你好".into(),
    }];
    let result = generate(
        port,
        "test-model",
        "test-only-credential",
        &messages,
        std::future::pending::<()>(),
        |part| {
            output.push_str(part);
            Ok(())
        },
    )
    .await
    .unwrap_or_else(|e| panic!("对话失败：{e}"));
    assert_eq!(result.text, "你好");
    assert_eq!(output, "你好");
    assert!(matches!(result.end, TurnEnd::Completed));
    server.await.unwrap_or_else(|e| panic!("测试服务：{e}"));
}

#[tokio::test]
async fn qwen3_requests_disable_thinking_by_default() {
    use tokio::io::AsyncWriteExt;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("测试端口：{e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("测试地址：{e}"))
        .port();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener
            .accept()
            .await
            .unwrap_or_else(|e| panic!("连接：{e}"));
        let request_body = read_http_request_body(&mut socket).await;
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"收到\"}}]}\n\ndata: [DONE]\n\n";
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        socket
            .write_all(header.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("响应头：{e}"));
        socket
            .write_all(body.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("响应体：{e}"));
        request_body
    });
    let messages = [Message {
        role: "user".into(),
        content: "你好".into(),
    }];
    let result = generate(
        port,
        "Qwen3-4B-GGUF",
        "test-only-credential",
        &messages,
        std::future::pending::<()>(),
        |_| Ok(()),
    )
    .await
    .unwrap_or_else(|e| panic!("对话失败：{e}"));
    assert_eq!(result.text, "收到");
    let request_body = server.await.unwrap_or_else(|e| panic!("测试服务：{e}"));
    #[derive(serde::Deserialize)]
    struct Request {
        chat_template_kwargs: ChatTemplateKwargs,
    }
    #[derive(serde::Deserialize)]
    struct ChatTemplateKwargs {
        enable_thinking: bool,
    }
    let request: Request =
        serde_json::from_str(&request_body).unwrap_or_else(|e| panic!("请求 JSON：{e}"));
    assert!(!request.chat_template_kwargs.enable_thinking);
}

#[test]
fn qwen3_thinking_switch_is_limited_to_the_verified_qwen3_4b_runtime() {
    use super::conversation::should_disable_thinking;

    assert!(should_disable_thinking("Qwen3-4B-GGUF"));
    assert!(should_disable_thinking("qwen3-4b-gguf"));
    assert!(!should_disable_thinking("Qwen3.5-4B-GGUF"));
    assert!(!should_disable_thinking("Qwen3-VL-4B-Instruct-GGUF"));
}

#[tokio::test]
async fn unavailable_model_explains_that_the_user_can_retry_later() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let bytes_read = socket.read(&mut request).await.unwrap();
        assert!(bytes_read > 0);
        socket.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
    });
    let messages = [Message {
        role: "user".into(),
        content: "你好".into(),
    }];
    let result = generate(
        port,
        "test-model",
        "test-only-credential",
        &messages,
        std::future::pending::<()>(),
        |_| Ok(()),
    )
    .await;
    let error = match result {
        Ok(_) => panic!("服务不可用时不应报告成功"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("请稍等片刻后重试"));
    server.await.unwrap();
}

#[tokio::test]
async fn local_busy_before_dispatch_is_retried_and_then_answers() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        for (status, body) in [
            (
                "503 Service Unavailable",
                "{\"error\":{\"code\":\"local_model_busy\"}}",
            ),
            (
                "200 OK",
                "data: {\"choices\":[{\"delta\":{\"content\":\"好了\"}}]}\n\ndata: [DONE]\n\n",
            ),
        ] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            let bytes_read = socket.read(&mut request).await.unwrap();
            assert!(bytes_read > 0);
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let messages = [Message {
        role: "user".into(),
        content: "你好".into(),
    }];
    let result = generate(
        port,
        "test-model",
        "test-only-credential",
        &messages,
        std::future::pending::<()>(),
        |_| Ok(()),
    )
    .await;
    assert_eq!(
        result
            .unwrap_or_else(|error| panic!("应在模型空闲后重试：{error}"))
            .text,
        "好了"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn local_busy_retries_are_bounded() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let body = "{\"error\":{\"code\":\"local_model_busy\"}}";
        for _ in 0..11 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            let bytes_read = socket.read(&mut request).await.unwrap();
            assert!(bytes_read > 0);
            let response = format!("HTTP/1.1 503 Service Unavailable\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    let messages = [Message {
        role: "user".into(),
        content: "你好".into(),
    }];
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        generate(
            port,
            "test-model",
            "test-only-credential",
            &messages,
            std::future::pending::<()>(),
            |_| Ok(()),
        ),
    )
    .await
    .unwrap();
    assert!(result.is_err(), "持续繁忙时必须结束并提示，而不是无限重试");
    server.await.unwrap();
}

#[tokio::test]
async fn cancellation_keeps_partial_output_and_marks_turn_incomplete() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("测试端口：{e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("测试地址：{e}"))
        .port();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener
            .accept()
            .await
            .unwrap_or_else(|e| panic!("连接：{e}"));
        let mut request = [0; 4096];
        let bytes_read = socket
            .read(&mut request)
            .await
            .unwrap_or_else(|e| panic!("读取：{e}"));
        assert!(bytes_read > 0);
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"前半句\"}}]}\n\n";
        let response = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n", body.len(), body);
        socket
            .write_all(response.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("响应：{e}"));
        std::future::pending::<()>().await;
    });
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut tx = Some(tx);
    let messages = [Message {
        role: "user".into(),
        content: "你好".into(),
    }];
    let result = generate(
        port,
        "test-model",
        "test-only-credential",
        &messages,
        async {
            rx.await
                .expect("the first streamed chunk sends the cancellation signal");
        },
        |_| {
            if let Some(sender) = tx.take() {
                sender
                    .send(())
                    .expect("the cancellation future is waiting for the signal");
            }
            Ok(())
        },
    )
    .await
    .unwrap_or_else(|e| panic!("对话失败：{e}"));
    assert_eq!(result.text, "前半句");
    assert!(matches!(result.end, TurnEnd::Cancelled));
    server.abort();
}

#[tokio::test]
async fn connection_close_without_done_keeps_partial_answer() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("测试端口：{e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("测试地址：{e}"))
        .port();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener
            .accept()
            .await
            .unwrap_or_else(|e| panic!("连接：{e}"));
        let mut request = [0; 4096];
        let bytes_read = socket
            .read(&mut request)
            .await
            .unwrap_or_else(|e| panic!("读取：{e}"));
        assert!(bytes_read > 0);
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"未完成\"}}]}\n\n";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        socket
            .write_all(response.as_bytes())
            .await
            .unwrap_or_else(|e| panic!("响应：{e}"));
    });
    let messages = [Message {
        role: "user".into(),
        content: "你好".into(),
    }];
    let result = generate(
        port,
        "test-model",
        "test-only-credential",
        &messages,
        std::future::pending::<()>(),
        |_| Ok(()),
    )
    .await
    .unwrap_or_else(|e| panic!("对话失败：{e}"));
    assert_eq!(result.text, "未完成");
    match result.end {
        TurnEnd::Interrupted(reason) => assert!(!reason.is_empty()),
        _ => panic!("应标记为中断"),
    }
    server.await.unwrap_or_else(|e| panic!("测试服务：{e}"));
}

#[test]
fn streamed_chinese_survives_every_network_split() {
    let wire = "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\r\n\r\ndata: [DONE]\n\n"
        .as_bytes();
    for split in 0..wire.len() {
        let mut decoder = Decoder::default();
        let mut chunks = decoder
            .push(&wire[..split])
            .unwrap_or_else(|e| panic!("前半段：{e}"));
        chunks.extend(
            decoder
                .push(&wire[split..])
                .unwrap_or_else(|e| panic!("后半段：{e}")),
        );
        assert_eq!(chunks.join(""), "你好");
        assert!(decoder.done);
    }
}

#[test]
fn reasoning_content_is_not_shown_as_a_normal_chat_answer() {
    let mut decoder = Decoder::default();
    let chunks = decoder
        .push(
            b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"private reasoning\"}}]}\n\n",
        )
        .unwrap_or_else(|e| panic!("解析模型流：{e}"));
    assert!(chunks.is_empty());
}

#[test]
fn history_keeps_other_models_and_incomplete_answers_off_context() {
    let directory = tempfile::tempdir().unwrap_or_else(|e| panic!("临时目录：{e}"));
    let profile = Profile::new(Some(directory.path().join("空 格模型")))
        .unwrap_or_else(|e| panic!("数据目录：{e}"));
    for (model, role, content, completed) in [
        ("model-a", "user", "我的问题", true),
        ("model-b", "assistant", "别的模型", true),
        ("model-a", "assistant", "中断回答", false),
        ("model-a", "assistant", "完整回答", true),
    ] {
        profile
            .append_message(
                model,
                &Message {
                    role: role.into(),
                    content: content.into(),
                },
                completed,
            )
            .unwrap_or_else(|e| panic!("写历史：{e}"));
    }
    let history = profile
        .recent_messages("model-a")
        .unwrap_or_else(|e| panic!("读历史：{e}"));
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].content, "我的问题");
    assert_eq!(history[1].content, "完整回答");
    assert!(profile.root.join("history.jsonl").is_file());
}

#[test]
fn cancelled_turn_is_not_added_to_future_context() {
    let directory = tempfile::tempdir().unwrap_or_else(|e| panic!("临时目录：{e}"));
    let profile = Profile::new(Some(directory.path().join("会话")))
        .unwrap_or_else(|e| panic!("数据目录：{e}"));
    for (role, content, completed) in [
        ("user", "第一个问题", true),
        ("assistant", "完整回答", true),
        ("user", "中断的问题", true),
        ("assistant", "未完成的回答", false),
    ] {
        profile
            .append_message(
                "model-a",
                &Message {
                    role: role.into(),
                    content: content.into(),
                },
                completed,
            )
            .unwrap_or_else(|e| panic!("写入：{e}"));
    }
    let messages = profile
        .recent_messages("model-a")
        .unwrap_or_else(|e| panic!("读取：{e}"));
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].content, "第一个问题");
    assert_eq!(messages[1].content, "完整回答");
}

#[test]
fn oversized_state_is_rejected_without_loading_the_whole_file() {
    let directory = tempfile::tempdir().unwrap_or_else(|e| panic!("临时目录：{e}"));
    let profile = Profile::new(Some(directory.path().join("终端数据")))
        .unwrap_or_else(|e| panic!("数据目录：{e}"));
    let path = profile.root.join("service.json");
    std::fs::write(&path, vec![b' '; 2 * 1024 * 1024])
        .unwrap_or_else(|e| panic!("写入测试文件：{e}"));
    assert!(profile.identity().is_err());
    assert!(path.exists());
}

async fn read_http_request_body(stream: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt;

    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let count = stream
            .read(&mut buffer)
            .await
            .unwrap_or_else(|e| panic!("读取请求：{e}"));
        assert!(count > 0, "请求连接提前关闭");
        request.extend_from_slice(&buffer[..count]);
        if let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&request[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            let body_start = header_end + 4;
            let body_end = body_start + content_length;
            if request.len() >= body_end {
                return String::from_utf8_lossy(&request[body_start..body_end]).into_owned();
            }
        }
    }
}
