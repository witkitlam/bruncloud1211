//! 可控后端、异步边界与真实组件事件的确定性回归，不访问网络或等待计时。
use super::super::{
    backend::{BackendFuture, Callback, ChatBackend, HttpBackend, LOCAL_DIGEST},
    catalog::{CatalogRestore, CatalogSelection, CatalogVersion, VersionStatus},
    model::{
        ChatModel, GenerationEvent, GenerationRequest, HistoryMessage, InferenceMetrics,
        InitializationRequest, MessageRole, ModelVariant, PreparedModel,
    },
    page::BackendHandle,
    preference::SavedModelPreference,
    state::ReasoningEffort,
};
use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[tokio::test]
async fn taskless_local_restore_returns_the_runtime_model_id_after_router_is_routable() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("测试监听");
    let base = format!("http://{}", listener.local_addr().expect("测试地址"));
    let response = |model_id: &str, route_status: &str| {
        format!(
            r#"{{"model_id":"{model_id}","status":"ready","route_status":"{route_status}","route_attachment_id":1,"capacity":null,"stage":"ready","state":"ready","endpoint":"http://127.0.0.1:1","pid":1,"last_heartbeat_unix_ms":1,"error":null,"events":[]}}"#
        )
    };
    let task = tokio::spawn(async move {
        for body in [response("model", "routable"), response("model", "routable")] {
            let (mut stream, _) = listener.accept().await.expect("请求");
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request).await.expect("读取请求");
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            );
            stream.write_all(reply.as_bytes()).await.expect("响应");
        }
    });

    let _restore = RestoreLocalInferenceEnvironment {
        server_url: std::env::var_os("BURNCLOUD_SERVER_URL"),
        api_token: std::env::var_os("BURNCLOUD_API_TOKEN"),
    };
    std::env::set_var("BURNCLOUD_SERVER_URL", &base);
    std::env::remove_var("BURNCLOUD_API_TOKEN");
    let variant = ModelVariant {
        id: "model.gguf".into(),
        quantization: "Q4_K_M".into(),
        runtime: "llama.cpp".into(),
        artifact_source: "https://huggingface.co/example/model.gguf".into(),
        expected_sha256: LOCAL_DIGEST.into(),
        ram_bytes: 1,
        vram_bytes: 0,
        disk_bytes: 1,
        file_size_bytes: Some(1),
    };
    let prepared = PreparedModel {
        model: ChatModel {
            id: "catalog:model".into(),
            name: "本地模型".into(),
            description: "测试".into(),
            updated_at: None,
            variants: vec![variant.clone()],
            catalog_selection: Some(CatalogSelection {
                name: "本地模型".into(),
                preset: None,
                version: CatalogVersion {
                    name: "本地模型".into(),
                    model: "example/model".into(),
                    source: "huggingface".into(),
                    revision: "main".into(),
                    resource_url: "https://huggingface.co/example/model".into(),
                    variants: vec![variant.clone()],
                    verified_variants: Vec::new(),
                },
            }),
        },
        variant,
        actual_sha256: LOCAL_DIGEST.into(),
        local_path: "/tmp/model.gguf".into(),
        route_model_id: None,
    };
    let backend = HttpBackend::default();
    let restored = backend
        .restore_local_model(prepared)
        .await
        .expect("已安装模型启动并接入 Router");
    assert_eq!(restored.route_model_id.as_deref(), Some("model"));
    task.abort();
}

struct RestoreLocalInferenceEnvironment {
    server_url: Option<std::ffi::OsString>,
    api_token: Option<std::ffi::OsString>,
}

impl Drop for RestoreLocalInferenceEnvironment {
    fn drop(&mut self) {
        restore_environment("BURNCLOUD_SERVER_URL", self.server_url.take());
        restore_environment("BURNCLOUD_API_TOKEN", self.api_token.take());
    }
}

fn restore_environment(name: &str, value: Option<std::ffi::OsString>) {
    match value {
        Some(value) => std::env::set_var(name, value),
        None => std::env::remove_var(name),
    }
}

fn backend_error(kind: ErrorKind, operation: Operation) -> ChatError {
    ChatError {
        kind,
        operation,
        reason: "受控后端失败".into(),
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "需要本机 BurnCloud GUI 服务、已部署 Qwen3 0.6B 与可用 Router"]
#[allow(
    clippy::too_many_lines,
    reason = "实机多轮路由验收需要按用户顺序保留完整请求和响应断言"
)]
async fn live_client_backend_returns_real_local_router_responses_across_turns() {
    let _restore = RestoreLocalInferenceEnvironment {
        server_url: std::env::var_os("BURNCLOUD_SERVER_URL"),
        api_token: std::env::var_os("BURNCLOUD_API_TOKEN"),
    };
    std::env::set_var("BURNCLOUD_SERVER_URL", "http://127.0.0.1:3000");
    std::env::remove_var("BURNCLOUD_API_TOKEN");

    let variant = ModelVariant {
        id: "Qwen_Qwen3-0.6B-Q4_K_M.gguf".into(),
        quantization: "Q4_K_M".into(),
        runtime: "llama.cpp".into(),
        artifact_source: "https://hf-mirror.com/bartowski/Qwen_Qwen3-0.6B-GGUF/resolve/main/Qwen_Qwen3-0.6B-Q4_K_M.gguf".into(),
        expected_sha256:
            "sha256:9acfc1e001311f34b4252001b626f2e466d592a42065f66571bff3790d4e1b14".into(),
        ram_bytes: 8 * super::super::model::GIB,
        vram_bytes: 4 * super::super::model::GIB,
        disk_bytes: 4 * super::super::model::GIB,
        file_size_bytes: Some(484_220_320),
    };
    let models_directory = std::env::var_os("BURNCLOUD_MODEL_DATA_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::data_local_dir().map(|directory| directory.join("BurnCloud/models")))
        .expect("BurnCloud 模型目录");
    let local_path = models_directory
        .join("hf-mirror/bartowski_Qwen_Qwen3-0.6B-GGUF/main")
        .join("9acfc1e001311f34b4252001b626f2e466d592a42065f66571bff3790d4e1b14")
        .join("Qwen_Qwen3-0.6B-Q4_K_M.gguf");
    let model = ChatModel {
        id: "qwen3-0.6b-live-router-test".into(),
        name: "Qwen3 0.6B 本机验收".into(),
        description: "本机路由真实推理验收".into(),
        updated_at: None,
        variants: vec![variant.clone()],
        catalog_selection: Some(CatalogSelection {
            name: "Qwen3 0.6B 本机验收".into(),
            preset: Some("qwen3-0.6b".into()),
            version: CatalogVersion {
                name: "Qwen3 0.6B 本机验收".into(),
                model: "bartowski/Qwen_Qwen3-0.6B-GGUF".into(),
                revision: "main".into(),
                source: "hf-mirror".into(),
                resource_url: "https://hf-mirror.com/bartowski/Qwen_Qwen3-0.6B-GGUF".into(),
                variants: vec![variant.clone()],
                verified_variants: Vec::new(),
            },
        }),
    };
    let prepared = PreparedModel {
        model,
        variant,
        actual_sha256: "sha256:9acfc1e001311f34b4252001b626f2e466d592a42065f66571bff3790d4e1b14"
            .into(),
        local_path: local_path.to_string_lossy().into_owned(),
        route_model_id: Some("Qwen_Qwen3-0.6B-Q4_K_M".into()),
    };
    let backend = HttpBackend::default();
    let first_events = Rc::new(RefCell::new(Vec::new()));
    let first_sink = Rc::clone(&first_events);
    let first = backend
        .generate(
            GenerationRequest {
                prepared: prepared.clone(),
                messages: vec![HistoryMessage {
                    role: MessageRole::User,
                    content: "请记住编号：雾灯 27。只回复：已记住。".into(),
                }],
                reasoning_effort: ReasoningEffort::Low,
                continue_incomplete: false,
            },
            Box::new(move |event| first_sink.borrow_mut().push(event)),
        )
        .await
        .expect("首轮真实 Router 推理必须成功");
    let _metrics = first;
    let first_reply = first_events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            GenerationEvent::Content(content) | GenerationEvent::ReplaceContent(content) => {
                Some(content.as_str())
            }
            _ => None,
        })
        .collect::<String>();
    assert!(!first_reply.trim().is_empty(), "首轮应有非空真实输出");

    let second_events = Rc::new(RefCell::new(Vec::new()));
    let second_sink = Rc::clone(&second_events);
    let second = backend
        .generate(
            GenerationRequest {
                prepared,
                messages: vec![
                    HistoryMessage {
                        role: MessageRole::User,
                        content: "请记住编号：雾灯 27。只回复：已记住。".into(),
                    },
                    HistoryMessage {
                        role: MessageRole::Assistant,
                        content: first_reply,
                    },
                    HistoryMessage {
                        role: MessageRole::User,
                        content: "前面编号是多少？只回答数字。".into(),
                    },
                ],
                reasoning_effort: ReasoningEffort::Low,
                continue_incomplete: false,
            },
            Box::new(move |event| second_sink.borrow_mut().push(event)),
        )
        .await
        .expect("第二轮真实 Router 推理必须成功");
    let _metrics = second;
    let second_reply = second_events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            GenerationEvent::Content(content) | GenerationEvent::ReplaceContent(content) => {
                Some(content.as_str())
            }
            _ => None,
        })
        .collect::<String>();
    assert!(second_reply.contains("27"), "多轮上下文应保留本轮编号");
}

#[test]
fn owned_model_names_and_unknown_dates_are_not_replaced_with_ids() {
    let mut state = ChatState::default();
    let mut models = catalog();
    models[0].name = "显示名称不同于 ID".into();
    models[0].updated_at = None;
    let id = models[0].id.clone();
    state.set_test_models(models);
    let selection = state.begin_selection(&id).expect("选择");
    state.finish_selection(selection, Ok(Vec::new()));
    assert_eq!(
        state.selected_model().expect("已选模型").name,
        "显示名称不同于 ID"
    );
    assert_eq!(state.selected_model_id(), Some(id.as_str()));
    assert_eq!(state.selected_model().expect("已选模型").updated_at, None);
}

#[test]
fn selection_queries_are_numbered_block_send_and_expose_failures() {
    let mut state = chat();
    state.set_draft("保留草稿".into());
    let old = state.begin_selection(MODEL).expect("选择");
    assert!(
        !state.can_switch_conversations(),
        "普通状态查询期间保持原导航约束"
    );
    let conversation_count = state.conversations().len();
    state.new_conversation();
    assert_eq!(state.conversations().len(), conversation_count);
    assert!(!state.can_send());
    assert!(state.send_message().is_none());
    let current = state.begin_selection(READY_MODEL).expect("重新选择");
    state.finish_selection(
        old,
        Err(backend_error(ErrorKind::Timeout, Operation::Status)),
    );
    assert!(state.status_loading());
    state.finish_selection(
        current,
        Err(backend_error(ErrorKind::ExecutionFailed, Operation::Status)),
    );
    assert!(state.status_error().is_some());
    assert!(!state.can_send());
    assert_eq!(state.selected_model_id(), Some(READY_MODEL));
    assert!(select(&mut state, READY_MODEL));
    assert!(state.can_send());
    assert_eq!(state.draft(), "保留草稿");
}

#[test]
fn status_rejects_mismatched_models_and_unverified_ready_versions() {
    for corruption in 0..4 {
        let mut state = chat();
        let request = state.begin_selection(MODEL).expect("选择");
        let mut ready = immediate(LocalBackend.model_status(READY_MODEL.into()))
            .expect("预置就绪")
            .remove(0);
        match corruption {
            0 => {}
            1 => ready.local_path.clear(),
            2 => ready.actual_sha256.clear(),
            _ => ready.variant.id = "other-version".into(),
        }
        state.finish_selection(request, Ok(vec![ready]));
        assert!(!state.is_model_ready(MODEL));
        assert!(state.status_error().is_some());
    }
}

#[test]
fn unknown_resources_and_multiple_gpus_never_add_vram_together() {
    let model = catalog().into_iter().find(|m| m.id == MODEL).expect("模型");
    let variant = &model.variants[1];
    let mut detected = hardware(DemoPlatform::Windows);
    detected.gpus = Some(vec![
        Gpu {
            name: "A".into(),
            available_bytes: Some(4 * GIB),
        },
        Gpu {
            name: "B".into(),
            available_bytes: Some(4 * GIB),
        },
    ]);
    assert_eq!(detected.max_vram(), Some(4 * GIB));
    assert!(!variant.fits(&detected));
    for unknown in 0..3 {
        let mut detected = hardware(DemoPlatform::Windows);
        match unknown {
            0 => detected.ram_bytes = None,
            1 => detected.gpus = None,
            _ => detected.disk_bytes = None,
        }
        assert!(!variant.fits(&detected));
        assert!(variant.shortfall(&detected).contains("未知"));
    }
}

#[test]
fn contradictory_hardware_callbacks_and_final_snapshot_fail_closed() {
    for final_result in [false, true] {
        let mut state = selected_chat();
        let id = send_pending(&mut state);
        state.hardware_event(id, HardwareEvent::Memory(Some(1)));
        state.hardware_event(id, HardwareEvent::Memory(Some(1)));
        assert_eq!(state.preparation().expect("流程").hardware_events.len(), 1);
        if final_result {
            state.finish_hardware(id, Ok(hardware(DemoPlatform::Windows)));
        } else {
            state.hardware_event(id, HardwareEvent::Memory(Some(2)));
        }
        assert_eq!(
            state.preparation().expect("流程").stage,
            PreparationStage::Failed
        );
        assert_eq!(state.draft(), "请介绍这个模型");
    }
}

#[test]
fn byte_progress_unknown_totals_duplicates_and_invalid_progress_are_explicit() {
    for invalid in [
        PreparationEvent::DownloadProgress {
            completed: 20,
            total: Some(10),
        },
        PreparationEvent::DownloadProgress {
            completed: 5,
            total: Some(0),
        },
    ] {
        let mut state = selected_chat();
        let id = start(&mut state);
        reach(&mut state, id, PreparationStage::Downloading);
        let progress = PreparationEvent::DownloadProgress {
            completed: 5,
            total: None,
        };
        state.preparation_event(id, progress.clone());
        state.preparation_event(id, progress);
        assert_eq!(state.preparation().expect("流程").progress(), None);
        state.preparation_event(id, invalid);
        assert_eq!(
            state.preparation().expect("流程").stage,
            PreparationStage::Failed
        );
    }
}

#[test]
fn download_task_id_is_recorded_and_cancel_invalidates_late_events() {
    let mut state = ChatState::default();
    let run_id = state
        .accept_catalog(
            CatalogSelection {
                name: "测试目录模型".into(),
                preset: None,
                version: CatalogVersion {
                    verified_variants: Vec::new(),
                    name: "测试目录模型".into(),
                    model: "Qwen/Test".into(),
                    source: "modelscope".into(),
                    revision: "master".into(),
                    resource_url: "https://modelscope.cn/models/Qwen/Test/files?Revision=master"
                        .into(),
                    variants: Vec::new(),
                },
            },
            VersionStatus::Downloadable,
            vec![ModelVariant {
                id: "q4".into(),
                quantization: "Q4_K_M".into(),
                runtime: "llama.cpp".into(),
                artifact_source: "modelscope".into(),
                expected_sha256: DEMO_DIGEST.into(),
                ram_bytes: GIB,
                vram_bytes: 0,
                disk_bytes: GIB,
                file_size_bytes: None,
            }],
        )
        .expect("目录模型");
    reach(&mut state, run_id, PreparationStage::Downloading);
    state.preparation_event(
        run_id,
        PreparationEvent::DownloadTaskCreated {
            task_id: "7".into(),
        },
    );
    assert_eq!(
        state
            .preparation()
            .expect("流程")
            .download_task_id
            .as_deref(),
        Some("7")
    );
    assert!(state
        .request_preparation_cancel(run_id)
        .is_some_and(|id| id == "7"));
    assert_eq!(
        state.preparation().expect("取消后的流程").stage,
        PreparationStage::Cancelled
    );
    assert_eq!(
        state.preparation().expect("取消后的流程").download_task_id,
        None
    );
    state.preparation_event(
        run_id,
        PreparationEvent::DownloadProgress {
            completed: 10,
            total: Some(10),
        },
    );
    assert_eq!(
        state.preparation().expect("迟到事件不能改写流程").stage,
        PreparationStage::Cancelled
    );

    let error = backend_error(
        ErrorKind::Timeout,
        Operation::Initialize(PreparationStage::Downloading),
    );
    assert!(state.finish_preparation_cancellation(run_id, error.clone()));
    let preparation = state.preparation().expect("取消失败后的流程");
    assert_eq!(preparation.stage, PreparationStage::Failed);
    assert_eq!(preparation.error, Some(error));
    assert!(!state.finish_preparation_cancellation(
        run_id,
        ChatError {
            kind: ErrorKind::ExecutionFailed,
            operation: Operation::Initialize(PreparationStage::Downloading),
            reason: "迟到错误".into(),
        },
    ));
}

#[test]
fn download_completion_enters_verifying_before_digest_result() {
    let mut state = selected_chat();
    let id = start(&mut state);
    reach(&mut state, id, PreparationStage::Downloading);
    state.preparation_event(
        id,
        PreparationEvent::DownloadProgress {
            completed: 5,
            total: Some(10),
        },
    );
    state.preparation_event(id, PreparationEvent::Downloaded);
    assert_eq!(
        state.preparation().expect("流程").stage,
        PreparationStage::Verifying
    );

    // 校验阶段允许暂时收到较早的进度快照，不能把它误判为非法状态。
    state.preparation_event(
        id,
        PreparationEvent::DownloadProgress {
            completed: 6,
            total: Some(11),
        },
    );
    assert_eq!(
        state.preparation().expect("流程").stage,
        PreparationStage::Verifying
    );
}

#[test]
fn missing_digest_wrong_expected_digest_and_empty_paths_cannot_mark_ready() {
    for (expected, actual, path) in [
        ("", "", "file"),
        (DEMO_DIGEST, "", "file"),
        (
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "file",
        ),
        (DEMO_DIGEST, DEMO_DIGEST, "  "),
    ] {
        let mut state = selected_chat();
        let id = send_pending(&mut state);
        reach(&mut state, id, PreparationStage::Verifying);
        state.preparation_event(
            id,
            PreparationEvent::Verified {
                expected: expected.into(),
                actual: actual.into(),
                path: path.into(),
            },
        );
        assert_eq!(
            state.preparation().expect("流程").stage,
            PreparationStage::Failed
        );
        assert!(state.preparation().expect("流程").local_path.is_none());
        assert!(!state.is_model_ready(MODEL));
        assert_eq!(state.draft(), "请介绍这个模型");
    }
}

#[test]
fn early_success_skipped_stages_and_mismatched_final_results_fail() {
    for corruption in 0..8 {
        let mut state = selected_chat();
        let id = send_pending(&mut state);
        reach(&mut state, id, PreparationStage::Downloading);
        let mut ready = prepared(&state);
        match corruption {
            0 => {}
            1 => state.preparation_event(id, PreparationEvent::Deployed),
            _ => {
                reach(&mut state, id, PreparationStage::Reporting);
                if corruption != 2 {
                    state.preparation_event(id, PreparationEvent::Reported);
                }
                match corruption {
                    3 => ready.variant.id = "wrong".into(),
                    4 => ready.model.id = "wrong".into(),
                    5 => ready.local_path = "wrong.gguf".into(),
                    6 => ready.actual_sha256.clear(),
                    _ => ready.variant.runtime = "wrong".into(),
                }
            }
        }
        assert!(state.finish_preparation(id, Ok(ready)).is_none());
        assert_eq!(
            state.preparation().expect("流程").stage,
            PreparationStage::Failed
        );
        assert!(!state.is_model_ready(MODEL));
        assert_eq!(state.draft(), "请介绍这个模型");
    }
}

#[test]
fn duplicate_success_and_stale_final_returns_resume_only_once() {
    let mut state = selected_chat();
    let id = send_pending(&mut state);
    reach(&mut state, id, PreparationStage::Reporting);
    let ready = prepared(&state);
    state.preparation_event(id, PreparationEvent::Reported);
    state.preparation_event(id, PreparationEvent::Reported);
    let plan = state
        .finish_preparation(id, Ok(ready.clone()))
        .expect("续聊一次");
    assert!(state.finish_preparation(id, Ok(ready)).is_none());
    assert!(state
        .finish_preparation(
            id,
            Err(backend_error(
                ErrorKind::Timeout,
                Operation::Initialize(PreparationStage::Reporting)
            ))
        )
        .is_none());
    assert_eq!(plan.request.messages.len(), 1);
    assert_eq!(plan.request.messages[0].content, "请介绍这个模型");
}

#[test]
fn generation_receives_real_history_effort_chunks_optional_metrics_and_errors() {
    let mut state = chat();
    assert!(select(&mut state, READY_MODEL));
    state.set_draft("第一问".into());
    let first = state.begin_generation().expect("首轮");
    state.generation_event(&first, GenerationEvent::Thinking("思考一".into()));
    state.generation_event(&first, GenerationEvent::Thinking("思考二".into()));
    chunk(&mut state, &first, "回答一");
    chunk(&mut state, &first, "回答二");
    state.complete_generation(&first, Ok(None));
    assert!(state.active_conversation().expect("会话").messages[1]
        .metrics
        .is_none());
    assert_eq!(
        state.active_conversation().expect("会话").messages[1]
            .thinking
            .as_deref(),
        Some("思考一思考二")
    );
    state.set_reasoning_effort(ReasoningEffort::ExtraHigh);
    state.set_draft("第二问".into());
    let second = state.begin_generation().expect("次轮");
    assert_eq!(second.request.reasoning_effort, ReasoningEffort::ExtraHigh);
    assert_eq!(
        second
            .request
            .messages
            .iter()
            .map(|m| (m.role, m.content.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (MessageRole::User, "第一问"),
            (MessageRole::Assistant, "回答一回答二"),
            (MessageRole::User, "第二问")
        ]
    );
    chunk(&mut state, &second, "部分回答");
    state.complete_generation(
        &second,
        Err(backend_error(ErrorKind::Timeout, Operation::Generate)),
    );
    let messages = &state.active_conversation().expect("会话").messages;
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[3].content, "部分回答");
    assert!(messages[3].metrics.is_none());
    assert_eq!(
        messages[3].error.as_ref().expect("原消息错误").kind,
        ErrorKind::Timeout
    );
    assert!(!chunk(&mut state, &second, "迟到内容"));
}

#[test]
fn local_backend_rejects_external_invalid_requests_without_waiting() {
    assert_eq!(
        immediate(LocalBackend.model_status(" ".into()))
            .expect_err("空 ID")
            .kind,
        ErrorKind::InvalidParameter
    );
    assert_eq!(
        immediate(LocalBackend.model_status("missing".into()))
            .expect_err("未知 ID")
            .kind,
        ErrorKind::NotFound
    );
    let mut state = selected_chat();
    let id = start(&mut state);
    reach(&mut state, id, PreparationStage::Downloading);
    let mut request = state.initialization_request(id).expect("输入快照");
    request.run_id = 0;
    assert_eq!(
        immediate(LocalBackend.initialize(request, Box::new(|_| panic!("无效参数不得回调"))))
            .expect_err("参数错误")
            .kind,
        ErrorKind::InvalidParameter
    );
}

#[derive(Default)]
struct ControlledBackend {
    calls: RefCell<Vec<String>>,
    requests: RefCell<Vec<GenerationRequest>>,
    restore_catalog_calls: Cell<usize>,
    hold_generation: bool,
    generation_callback: Rc<RefCell<Option<Callback<GenerationEvent>>>>,
    generation_dropped: Rc<Cell<bool>>,
    initialization_gate: RefCell<Option<tokio::sync::oneshot::Receiver<()>>>,
    status_gate: RefCell<Option<tokio::sync::oneshot::Receiver<()>>>,
    fail_search: Cell<bool>,
    fail_initialization: Cell<bool>,
    fail_generation: bool,
    invalid_pending_initialization: bool,
    initialization_dropped: Rc<Cell<bool>>,
}
struct DropNotice(Rc<Cell<bool>>);
impl Drop for DropNotice {
    fn drop(&mut self) {
        self.0.set(true);
    }
}
impl ChatBackend for ControlledBackend {
    fn search(&self, keyword: String) -> BackendFuture<Vec<ChatModel>> {
        self.calls.borrow_mut().push(format!("search:{keyword}"));
        let fail = self.fail_search.replace(false);
        Box::pin(async move {
            if fail {
                Err(backend_error(ErrorKind::Timeout, Operation::Search))
            } else {
                Ok(catalog().into_iter().filter(|m| m.id == MODEL).collect())
            }
        })
    }
    fn model_status(&self, model: String) -> BackendFuture<Vec<PreparedModel>> {
        self.calls.borrow_mut().push(format!("status:{model}"));
        let gate = self.status_gate.borrow_mut().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.await.expect("测试释放状态查询");
            }
            Ok(Vec::new())
        })
    }
    fn restore_catalog_model(
        &self,
        _preference: SavedModelPreference,
    ) -> BackendFuture<CatalogRestore> {
        self.restore_catalog_calls
            .set(self.restore_catalog_calls.get().saturating_add(1));
        Box::pin(async { Err(backend_error(ErrorKind::NotConnected, Operation::Status)) })
    }
    fn detect_hardware(
        &self,
        mut callback: Callback<HardwareEvent>,
    ) -> BackendFuture<DemoHardware> {
        self.calls.borrow_mut().push("hardware".into());
        Box::pin(async move {
            let hardware = hardware(DemoPlatform::Windows);
            callback(HardwareEvent::Cpu(hardware.cpu.clone().expect("CPU")));
            callback(HardwareEvent::Gpus(hardware.gpus.clone().expect("GPU")));
            callback(HardwareEvent::Memory(hardware.ram_bytes));
            callback(HardwareEvent::Disk(hardware.disk_bytes));
            Ok(hardware)
        })
    }
    fn initialize(
        &self,
        request: InitializationRequest,
        mut callback: Callback<PreparationEvent>,
    ) -> BackendFuture<PreparedModel> {
        self.calls
            .borrow_mut()
            .push(format!("initialize:{}", request.run_id));
        let fail = self.fail_initialization.get();
        let invalid_pending = self.invalid_pending_initialization;
        let gate = self.initialization_gate.borrow_mut().take();
        let notice = DropNotice(self.initialization_dropped.clone());
        Box::pin(async move {
            let _notice = notice;
            if let Some(gate) = gate {
                gate.await.expect("测试释放模型准备");
            }
            if invalid_pending {
                callback(PreparationEvent::Deployed);
                std::future::pending::<()>().await;
            }
            callback(PreparationEvent::DownloadProgress {
                completed: 5,
                total: None,
            });
            if fail {
                return Err(backend_error(
                    ErrorKind::ExecutionFailed,
                    Operation::Initialize(PreparationStage::Downloading),
                ));
            }
            callback(PreparationEvent::Downloaded);
            callback(PreparationEvent::Verified {
                expected: request.variant.expected_sha256.clone(),
                actual: DEMO_DIGEST.into(),
                path: "controlled.gguf".into(),
            });
            for event in [
                PreparationEvent::PackageLoaded,
                PreparationEvent::Deployed,
                PreparationEvent::Healthy,
                PreparationEvent::Reported,
            ] {
                callback(event);
            }
            Ok(PreparedModel {
                route_model_id: None,
                model: request.model,
                variant: request.variant,
                actual_sha256: DEMO_DIGEST.into(),
                local_path: "controlled.gguf".into(),
            })
        })
    }
    fn generate(
        &self,
        request: GenerationRequest,
        mut callback: Callback<GenerationEvent>,
    ) -> BackendFuture<Option<InferenceMetrics>> {
        self.calls.borrow_mut().push("generate".into());
        self.requests.borrow_mut().push(request);
        callback(GenerationEvent::Content("接口分段一".into()));
        callback(GenerationEvent::Thinking("接口思考".into()));
        callback(GenerationEvent::Content("接口分段二".into()));
        self.generation_callback.borrow_mut().replace(callback);
        let hold = self.hold_generation;
        let fail = self.fail_generation;
        let notice = DropNotice(self.generation_dropped.clone());
        Box::pin(async move {
            let _notice = notice;
            if hold {
                std::future::pending::<()>().await;
            }
            if fail {
                Err(backend_error(ErrorKind::Timeout, Operation::Generate))
            } else {
                Ok(None)
            }
        })
    }
}

#[path = "ui_tests.rs"]
mod ui_tests;

#[test]
fn changed_artifact_identity_invalidates_only_that_version_and_generation_uses_current_one() {
    let mut state = chat();
    let mut model = catalog().into_iter().find(|m| m.id == MODEL).expect("模型");
    let selection = state.begin_selection(MODEL).expect("选择");
    let ready: Vec<_> = model
        .variants
        .iter()
        .map(|variant| PreparedModel {
            route_model_id: None,
            model: model.clone(),
            variant: variant.clone(),
            actual_sha256: DEMO_DIGEST.into(),
            local_path: "valid.gguf".into(),
        })
        .collect();
    state.finish_selection(selection, Ok(ready));
    model.variants[0].expected_sha256 =
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into();
    state.set_test_models(vec![model.clone()]);
    assert!(state.is_model_ready(MODEL));
    state.set_draft("不得使用旧摘要版本".into());
    let plan = state.begin_generation().expect("另一版本仍可用");
    assert_eq!(plan.request.prepared.variant.id, "q8");
    drop(state.interrupt_active_generations());
    model.variants[1].expected_sha256 = model.variants[0].expected_sha256.clone();
    state.set_test_models(vec![model]);
    assert!(!state.is_model_ready(MODEL));
}

#[test]
fn local_generation_rejects_empty_history_system_cards_and_unsupported_runtime() {
    let mut state = chat();
    assert!(select(&mut state, READY_MODEL));
    state.set_draft("问题".into());
    let plan = state.begin_generation().expect("生成");
    for invalid in 0..4 {
        let mut request = *plan.request.clone();
        match invalid {
            0 => request.messages.clear(),
            1 => request.messages[0].role = MessageRole::System,
            2 => request.messages[0].content.clear(),
            _ => {
                request.prepared.variant.runtime = "unsupported".into();
                request.prepared.model.variants[0].runtime = "unsupported".into();
            }
        }
        let result =
            immediate(LocalBackend.generate(request, Box::new(|_| panic!("非法请求不能生成增量"))));
        assert!(result.is_err());
    }
}

#[test]
fn reselecting_changed_model_snapshot_creates_a_new_preparation_card() {
    let mut state = selected_chat();
    let id = start(&mut state);
    complete(&mut state, id);
    let mut model = state.selected_model().expect("模型");
    model.variants[0].expected_sha256 =
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into();
    state.set_test_models(vec![model.clone()]);
    assert!(!state.is_model_ready(MODEL));
    let selection = state.begin_selection(MODEL).expect("重新选择");
    state.finish_selection(selection, Ok(Vec::new()));
    assert_eq!(
        state.preparation().expect("新卡片").stage,
        PreparationStage::AwaitingStart
    );
    assert_eq!(state.preparation().expect("新卡片").model, model);
    assert!(state
        .start_preparation(state.preparation().expect("新卡片").run_id)
        .is_some());
}
