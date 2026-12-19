#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "生命周期回归测试使用临时工件，失败时直接显示测试前提。"
)]

use super::*;
use burncloud_node_runtime::{
    deployment::DeploymentService, ArtifactVerificationStatus, FakeHealthProbe, FakeProcessManager,
    FakeReadinessProbe, FakeRuntimeAdapter, FakeRuntimePreparer, PreparedArtifact, PreparedRuntime,
    ProcessError, ProcessHandle, ProcessManager, ProcessSpec, RuntimeAdapter,
};

struct RejectingProcessManager;

#[async_trait::async_trait]
impl ProcessManager for RejectingProcessManager {
    async fn start(&self, _: ProcessSpec) -> Result<ProcessHandle, ProcessError> {
        Ok(ProcessHandle { pid: 43 })
    }

    async fn stop(&self, _: ProcessHandle) -> Result<(), ProcessError> {
        Err(ProcessError::StopFailed("受控停止失败".into()))
    }

    async fn is_running(&self, _: ProcessHandle) -> Result<bool, ProcessError> {
        Ok(true)
    }
}

#[tokio::test]
async fn shutdown_stops_models_owned_by_the_server_deployment_service() {
    let events = Arc::new(DeploymentEventStore::default());
    let publisher: Arc<dyn DeploymentEventPublisher> = events.clone();
    let (service, _errors) = DeploymentService::new(
        Arc::new(FakeProcessManager::new(42)),
        Arc::new(FakeReadinessProbe),
        Arc::new(FakeHealthProbe),
        publisher,
    );
    let model_file = tempfile::NamedTempFile::new().expect("模型工件");
    let artifact = PreparedArtifact::new(model_file.path(), ArtifactVerificationStatus::Verified)
        .expect("已验证模型工件");
    let adapter: Arc<dyn RuntimeAdapter> = Arc::new(FakeRuntimeAdapter);
    service
        .deploy_prepared(
            "shutdown-test-model".into(),
            artifact,
            PreparedRuntime {
                executable: "fake-runtime".into(),
            },
            adapter,
        )
        .await
        .expect("部署到受管进程服务");

    let deployment = NodeDeploymentState::new(
        Arc::new(service),
        Arc::new(FakeRuntimePreparer),
        events.clone(),
    );
    deployment
        .stop_all()
        .await
        .expect("本服务拥有的模型应被停止");

    assert_eq!(
        events
            .get("shutdown-test-model")
            .await
            .expect("部署快照")
            .status,
        "stopped"
    );
}

#[tokio::test]
async fn shutdown_reports_model_stop_failures_instead_of_succeeding() {
    let events = Arc::new(DeploymentEventStore::default());
    let publisher: Arc<dyn DeploymentEventPublisher> = events.clone();
    let (service, _errors) = DeploymentService::new(
        Arc::new(RejectingProcessManager),
        Arc::new(FakeReadinessProbe),
        Arc::new(FakeHealthProbe),
        publisher,
    );
    let model_file = tempfile::NamedTempFile::new().expect("模型工件");
    let artifact = PreparedArtifact::new(model_file.path(), ArtifactVerificationStatus::Verified)
        .expect("已验证模型工件");
    service
        .deploy_prepared(
            "shutdown-stop-failure-model".into(),
            artifact,
            PreparedRuntime {
                executable: "fake-runtime".into(),
            },
            Arc::new(FakeRuntimeAdapter),
        )
        .await
        .expect("登记受控运行时");
    let deployment = NodeDeploymentState::new(
        Arc::new(service),
        Arc::new(FakeRuntimePreparer),
        events.clone(),
    );

    assert!(deployment.stop_all().await.is_err());
    assert_ne!(
        events
            .get("shutdown-stop-failure-model")
            .await
            .expect("部署快照")
            .status,
        "stopped",
        "停止失败不能伪报模型已退出"
    );
}
