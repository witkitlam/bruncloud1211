use super::super::{
    catalog::{CatalogRestore, CatalogSelection, CatalogVersion, DeploymentRestore},
    model::{ModelVariant, GIB},
    preference::SavedModelPreference,
};
use super::*;

const DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn variant() -> ModelVariant {
    ModelVariant {
        id: "Q4_K_M.gguf".into(),
        quantization: "Q4_K_M".into(),
        runtime: "llama.cpp".into(),
        artifact_source: "https://hf-mirror.com/Qwen/Qwen3-4B/resolve/main/Q4_K_M.gguf".into(),
        expected_sha256: DIGEST.into(),
        ram_bytes: GIB,
        vram_bytes: 0,
        disk_bytes: GIB,
        file_size_bytes: Some(1),
    }
}

fn local_preference() -> SavedModelPreference {
    let selection = CatalogSelection {
        name: "Qwen3-4B".into(),
        preset: None,
        version: CatalogVersion {
            name: "Qwen3-4B".into(),
            model: "Qwen/Qwen3-4B".into(),
            source: "hf-mirror".into(),
            revision: "main".into(),
            resource_url: "https://hf-mirror.com/Qwen/Qwen3-4B".into(),
            variants: vec![variant()],
            verified_variants: Vec::new(),
        },
    };
    let mut preference = SavedModelPreference::from_selection(&selection);
    preference.variant_id = Some("Q4_K_M.gguf".into());
    preference.checksum = Some(DIGEST.into());
    preference
}

#[test]
fn startup_local_restore_is_consumed_before_preparation() {
    let preference = local_preference();
    let mut state = ChatState::default();
    let id = state
        .begin_saved_restore(preference.clone())
        .expect("启动本地模型恢复");

    state.finish_saved_restore(
        id,
        Ok(CatalogRestore {
            selection: preference.selection(vec![variant()]),
            deployment: DeploymentRestore::LocalStart {
                actual_sha256: DIGEST.into(),
                local_path: "/local/Qwen3-4B.gguf".into(),
            },
        }),
    );

    let continuation = saved_restore_continuation(&mut state, None);
    assert!(matches!(continuation, SavedRestoreContinuation::Local(_)));
    assert!(state.preparation().is_none());
}
