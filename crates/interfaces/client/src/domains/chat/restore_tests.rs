use super::*;
use crate::domains::chat::{
    catalog::{CatalogRestore, CatalogVersion, DeploymentRestore},
    model::{Platform, GIB},
};

const DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn variant() -> ModelVariant {
    ModelVariant {
        id: "Q4_K_M.gguf".into(),
        quantization: "Q4_K_M".into(),
        runtime: "llama.cpp".into(),
        artifact_source: "https://hf-mirror.com/Qwen/Qwen3-8B/resolve/main/Q4_K_M.gguf".into(),
        expected_sha256: DIGEST.into(),
        ram_bytes: GIB,
        vram_bytes: 0,
        disk_bytes: GIB,
        file_size_bytes: Some(1),
    }
}

fn preference(task_id: Option<&str>) -> SavedModelPreference {
    let selection = CatalogSelection {
        name: "Qwen3-8B".into(),
        preset: None,
        version: CatalogVersion {
            name: "Qwen3-8B".into(),
            model: "Qwen/Qwen3-8B".into(),
            source: "hf-mirror".into(),
            revision: "main".into(),
            resource_url: "https://hf-mirror.com/Qwen/Qwen3-8B".into(),
            variants: vec![variant()],
            verified_variants: Vec::new(),
        },
    };
    let mut saved = SavedModelPreference::from_selection(&selection);
    saved.variant_id = Some(variant().id);
    saved.checksum = Some(variant().expected_sha256);
    saved.deployment_task_id = task_id.map(str::to_string);
    saved
}

fn restored(deployment: DeploymentRestore) -> CatalogRestore {
    let saved = preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9"));
    CatalogRestore {
        selection: saved.selection(vec![variant()]),
        deployment,
    }
}

#[test]
fn startup_restores_the_selected_model_before_the_status_request_finishes() {
    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("启动恢复");

    assert!(!state.preference_loading());
    assert!(state.status_loading());
    assert!(
        state.can_switch_conversations(),
        "已保存模型恢复时可以切换会话"
    );
    assert_eq!(
        state.selected_model().as_ref().map(ChatModel::id),
        Some("catalog:hf-mirror:13:Qwen/Qwen3-8B:4:main")
    );
    assert!(state.selected_model().is_some());
    assert_eq!(
        state.finish_saved_restore(id, Ok(restored(DeploymentRestore::NotTracked))),
        None
    );
    assert!(!state.status_loading());
    assert!(!state.is_model_ready(state.selected_model_id().expect("已选模型")));
}

#[test]
fn choosing_an_installed_model_preserves_the_previous_models_conversation() {
    let mut state = ChatState::default();
    let old = state.active_conversation_mut().expect("当前会话");
    old.model_id = Some("old-model".into());
    old.messages.push(ChatMessage {
        role: MessageRole::User,
        content: "旧模型的问题".into(),
        thinking: None,
        thinking_open: false,
        streaming: false,
        copied: false,
        metrics: None,
        error: None,
        preparation: None,
        model_identity: None,
    });
    let old_id = old.id.clone();

    state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("选择已安装模型");

    assert_eq!(state.conversations().len(), 2);
    assert_ne!(state.active_conversation().unwrap().id, old_id);
    assert!(state.active_conversation().unwrap().messages.is_empty());
    assert_eq!(state.conversations()[0].messages[0].content, "旧模型的问题");
}

#[test]
fn switching_installed_models_forgets_only_stopped_runtime() {
    let mut state = ChatState::default();
    let mut old_model = chat_model_from_selection(&preference(None).selection(vec![variant()]));
    old_model.id = "old-model".into();
    let old = PreparedModel {
        model: old_model,
        variant: variant(),
        actual_sha256: DIGEST.into(),
        local_path: "/local/old.gguf".into(),
        route_model_id: Some("old-runtime".into()),
    };
    let mut target = old.clone();
    target.model.id = "target-model".into();
    target.route_model_id = Some("target-runtime".into());
    state.ready_models = vec![old, target];

    assert_eq!(
        state.other_ready_route_ids("target-model"),
        vec!["old-runtime"]
    );
    state.forget_ready_route("old-runtime");
    assert_eq!(state.ready_models.len(), 1);
    assert_eq!(
        state.ready_models[0].route_model_id.as_deref(),
        Some("target-runtime")
    );
}

#[test]
fn switching_conversations_during_restore_does_not_redirect_the_result() {
    let mut state = ChatState::default();
    let ready_selection = preference(None).selection(vec![variant()]);
    let mut ready_model = chat_model_from_selection(&ready_selection);
    ready_model.id = "ready-local-model".into();
    let ready = PreparedModel {
        model: ready_model.clone(),
        variant: variant(),
        actual_sha256: DIGEST.into(),
        local_path: "/local/ready-model.gguf".into(),
        route_model_id: Some("ready-local-route".into()),
    };
    state.upsert_model(ready_model.clone());
    state.record_ready(ready);
    state.selected_model_id = Some(ready_model.id.clone());
    state.active_conversation_mut().unwrap().model_id = Some(ready_model.id.clone());
    let first = state.active_conversation().unwrap().id.clone();
    state.new_conversation();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .unwrap();
    let target = state.selected_model_id().unwrap().to_owned();
    assert_eq!(state.conversations().len(), 2);
    assert!(state.preparation().is_none());
    assert!(state.select_conversation(&first));
    state.set_draft("另一个会话".into());
    assert!(state.can_send(), "已就绪会话不应被另一个模型的恢复锁住");
    state.finish_saved_restore(
        id,
        Ok(restored(DeploymentRestore::Ready {
            route_model_id: "restored-qwen".into(),
            actual_sha256: DIGEST.into(),
            local_path: "/local/model.gguf".into(),
        })),
    );
    assert!(state.is_active_conversation(&first));
    assert_eq!(state.draft(), "另一个会话");
    assert_eq!(state.selected_model_id(), Some(ready_model.id.as_str()));
    assert!(state.is_model_ready(&target));
    let (retry_id, _) = state
        .begin_saved_retry()
        .expect("目标模型可单独重试状态查询");
    state.finish_saved_restore(
        retry_id,
        Err(ChatError {
            kind: ErrorKind::NotConnected,
            operation: Operation::Status,
            reason: "本机模型服务暂时不可用".into(),
        }),
    );
    assert!(
        state.status_error().is_some(),
        "后台恢复失败要留给目标会话处理"
    );
    assert!(state.can_send(), "一个模型的恢复失败不应阻塞其他就绪模型");
    assert!(matches!(
        state.send_message(),
        Some(ChatAction::Generate(_))
    ));
}

#[test]
fn matching_ready_task_restores_chat_readiness_without_preparation() {
    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("启动恢复");
    assert!(state.preparation().is_none(), "冷启动不应插入待部署卡片");
    state.set_draft("你好".into());
    assert!(!state.can_send());
    assert_eq!(
        state.finish_saved_restore(
            id,
            Ok(restored(DeploymentRestore::Ready {
                route_model_id: "restored-qwen".into(),
                actual_sha256: DIGEST.into(),
                local_path: "/freshly-verified/model.gguf".into(),
            })),
        ),
        None
    );

    let selected_id = state.selected_model_id().expect("模型仍选中").to_string();
    assert!(state.is_model_ready(&selected_id));
    assert!(
        state.preparation().is_none(),
        "恢复成功不应插入部署成功卡片"
    );
    assert_eq!(state.draft(), "你好");
    assert!(matches!(
        state.send_message(),
        Some(ChatAction::Generate(_))
    ));
}

#[test]
fn taskless_verified_model_starts_locally_without_preparation() {
    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(None))
        .expect("启动本地模型恢复");

    assert_eq!(
        state.finish_saved_restore(
            id,
            Ok(restored(DeploymentRestore::LocalStart {
                actual_sha256: DIGEST.into(),
                local_path: "/local/Qwen3-8B.gguf".into(),
            })),
        ),
        None
    );
    assert!(
        state.preparation().is_none(),
        "本地恢复不应创建首次部署卡片"
    );

    let pending = state
        .take_pending_local_restore()
        .expect("应交给后台直接启动本地模型");
    assert_eq!(pending.local_path, "/local/Qwen3-8B.gguf");
    assert!(pending.route_model_id.is_none());

    let mut running = pending.clone();
    running.route_model_id = Some("Qwen3-8B.gguf".into());
    state.finish_local_restore(pending, Ok(running));

    let selected_id = state.selected_model_id().expect("模型仍选中").to_string();
    assert!(state.is_model_ready(&selected_id));
    assert!(!state.is_busy());
    assert!(state.status_error().is_none());
}

#[test]
fn new_conversation_can_reselect_a_restored_model_without_preparing_again() {
    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("启动恢复");
    state.finish_saved_restore(
        id,
        Ok(restored(DeploymentRestore::Ready {
            route_model_id: "restored-qwen".into(),
            actual_sha256: DIGEST.into(),
            local_path: "/freshly-verified/model.gguf".into(),
        })),
    );

    let selected_id = state.selected_model_id().expect("恢复的模型").to_string();
    let preparation_id = state.preparation_id;
    state.new_conversation();

    assert!(state.saved_ready_catalog_model().is_some());
    assert!(state.select_saved_ready_model());
    assert_eq!(state.selected_model_id(), Some(selected_id.as_str()));
    assert_eq!(state.preparation_id, preparation_id);
    assert!(state.preparation().is_none());
    assert!(state.is_model_ready(&selected_id));

    state.set_draft("记住 37".into());
    let Some(ChatAction::Generate(plan)) = state.send_message() else {
        panic!("新会话应直接复用已就绪模型，不得再次准备")
    };
    assert_eq!(
        plan.request.prepared.local_path,
        "/freshly-verified/model.gguf"
    );
    assert_eq!(
        plan.request.prepared.route_model_id.as_deref(),
        Some("restored-qwen")
    );
}

#[test]
fn explicit_failure_starts_only_one_recovery_and_keeps_the_exact_variant() {
    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("启动恢复");
    let run_id = state
        .finish_saved_restore(id, Ok(restored(DeploymentRestore::RetryRequired)))
        .expect("失败任务仅触发一次恢复");
    assert!(state.saved_preference().expect("偏好").restore_attempted);

    let hardware = Hardware {
        platform: Some(Platform::Linux),
        ram_bytes: Some(8 * GIB),
        disk_bytes: Some(8 * GIB),
        ..Hardware::default()
    };
    state.finish_model_resolution(
        run_id,
        Ok(ModelResolution {
            hardware,
            variants: vec![variant()],
            reason: None,
        }),
    );
    let request = state
        .initialization_request(run_id)
        .expect("自动恢复选择相同 Variant");
    assert_eq!(request.variant.id, "Q4_K_M.gguf");
    assert_eq!(request.variant.expected_sha256, DIGEST);
}

#[test]
fn exhausted_retry_cancelled_and_unknown_states_preserve_selection_without_starting_work() {
    for outcome in [
        DeploymentRestore::Cancelled,
        DeploymentRestore::Hold("状态未知".into()),
    ] {
        let mut state = ChatState::default();
        let id = state
            .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
            .expect("启动恢复");
        assert_eq!(
            state.finish_saved_restore(id, Ok(restored(outcome.clone()))),
            None
        );
        assert!(state.selected_model().is_some());
        assert!(state.status_error().is_some());
        assert!(!state.is_busy());
        assert_eq!(
            state.manual_preparation_allowed(),
            outcome == DeploymentRestore::Cancelled
        );
    }

    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("新进程允许一次自动恢复");
    assert!(state
        .finish_saved_restore(id, Ok(restored(DeploymentRestore::RetryRequired)))
        .is_some());
    assert!(state.saved_preference().expect("偏好").restore_attempted);
    state.finish_model_resolution(
        state.preparation().expect("恢复卡片").run_id,
        Err(ChatError {
            kind: ErrorKind::ExecutionFailed,
            operation: Operation::Status,
            reason: "恢复失败".into(),
        }),
    );
    let (retry_id, _) = state.begin_saved_retry().expect("同一进程的手动重试");
    assert_eq!(
        state.finish_saved_restore(retry_id, Ok(restored(DeploymentRestore::RetryRequired))),
        None
    );
    assert!(state.manual_preparation_allowed());
    assert!(!state.is_busy());
}

#[test]
fn status_query_error_and_identity_mismatch_never_start_a_deployment() {
    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("启动恢复");
    let error = ChatError {
        kind: ErrorKind::NotConnected,
        operation: Operation::Status,
        reason: "查询超时".into(),
    };
    assert_eq!(state.finish_saved_restore(id, Err(error)), None);
    assert!(state.selected_model().is_some());
    assert!(state.status_error().is_some());
    assert!(!state.manual_preparation_allowed());

    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("启动恢复");
    let mut mismatch = restored(DeploymentRestore::RetryRequired);
    mismatch.selection.version.revision = "another-revision".into();
    assert_eq!(state.finish_saved_restore(id, Ok(mismatch)), None);
    assert!(state.selected_model().is_some());
    assert!(state.status_error().is_some());
    assert!(!state.manual_preparation_allowed());
}

#[test]
fn taskless_saved_selection_without_variant_recovers_to_the_picker_once() {
    let mut saved = preference(None);
    saved.variant_id = None;
    saved.checksum = None;
    // Simulate the marker persisted by an earlier process that tried and failed recovery.
    saved.restore_attempted = true;
    let mut state = ChatState::default();
    let id = state.begin_saved_restore(saved).expect("启动恢复");
    let run_id = state
        .finish_saved_restore(id, Ok(restored(DeploymentRestore::RetryRequired)))
        .expect("所选版本只恢复一次");
    assert!(state.selected_model().is_some());
    assert!(state.is_busy());
    assert!(state.saved_preference().expect("偏好").restore_attempted);
    assert!(!state.manual_preparation_allowed());
    assert_eq!(
        state.preparation().map(|preparation| preparation.run_id),
        Some(run_id)
    );
    assert_eq!(
        state.finish_saved_restore(id, Ok(restored(DeploymentRestore::RetryRequired))),
        None,
        "同一选择的迟到结果不能启动第二次恢复"
    );
}

#[test]
fn recovery_guard_is_persistable_before_any_automatic_request_starts() {
    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference(Some("c9471f6d-649f-464d-8a3d-1ab02be7bcf9")))
        .expect("启动恢复");
    let run_id = state
        .finish_saved_restore(id, Ok(restored(DeploymentRestore::RetryRequired)))
        .expect("只认领一次自动恢复");

    state.block_saved_auto_restore(run_id);

    assert!(!state.is_busy());
    assert_eq!(
        state.preparation().map(|preparation| preparation.stage),
        Some(PreparationStage::AwaitingStart)
    );
    assert!(state.manual_preparation_allowed());
    assert!(state.saved_preference().expect("偏好").restore_attempted);
    assert!(state.start_saved_preparation_manually().is_some());
}
