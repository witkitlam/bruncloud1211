use super::{
    extract_filename_from_url, extract_legacy_repository_filename_from_url, is_non_public_address,
    sanitize_filename, validate_resolved_addresses, validate_url,
};
use std::net::IpAddr;

#[test]
fn extracts_artifact_filename_from_supported_download_links() {
    let cases = [
        (
            "https://huggingface.co/TinyLlama/TinyLlama-1.1B-Chat-v1.0/resolve/main/model.safetensors",
            Some("model.safetensors"),
        ),
        (
            "https://huggingface.co/facebook/bart-large-cnn/resolve/main/rust_model.ot",
            Some("rust_model.ot"),
        ),
        (
            "https://huggingface.co/google-bert/bert-base-uncased/resolve/main/vocab.txt",
            Some("vocab.txt"),
        ),
        (
            "https://hf-mirror.com/Qwen/Qwen2.5-7B-Instruct/resolve/main/config.json",
            Some("config.json"),
        ),
        (
            "https://modelscope.cn/models/Qwen/Qwen2.5-7B-Instruct/resolve/master/config.json?view=false",
            Some("config.json"),
        ),
        (
            "https://modelscope.cn/api/v1/models/Qwen/Qwen2.5-7B-Instruct/repo?Revision=master&FilePath=config.json",
            Some("Qwen2.5-7B-Instruct"),
        ),
        (
            "https://huggingface.co/Qwen/Qwen2.5-7B-Instruct",
            None,
        ),
    ];

    for (url, expected) in cases {
        assert_eq!(extract_filename_from_url(url).as_deref(), expected, "{url}");
    }
}

#[test]
fn legacy_repository_filename_is_available_only_for_resolve_urls() {
    assert_eq!(
        extract_legacy_repository_filename_from_url(
            "https://hf-mirror.com/Qwen/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-Q4_K_M.gguf"
        )
        .as_deref(),
        Some("Qwen3-4B-GGUF")
    );
    assert_eq!(
        extract_legacy_repository_filename_from_url(
            "https://modelscope.cn/api/v1/models/Qwen/model/repo?Revision=main"
        ),
        None
    );
}

#[test]
fn sanitizes_filename_and_rejects_empty_results() {
    assert!(matches!(
        sanitize_filename("../model\\file.gguf"),
        Ok(name) if name == "..modelfile.gguf"
    ));
    assert!(matches!(
        sanitize_filename("CON.txt"),
        Ok(name) if name == "_CON.txt"
    ));

    for filename in [".", "..", "...", "", "   "] {
        assert!(
            sanitize_filename(filename).is_err(),
            "{filename:?} must be rejected"
        );
    }
}

#[test]
fn classifies_non_public_and_public_ip_addresses() {
    for value in ["127.0.0.1", "10.1.2.3", "169.254.1.1", "::1", "fc00::1"] {
        let address = match value.parse::<IpAddr>() {
            Ok(address) => address,
            Err(error) => panic!("固定测试地址无效 {value}: {error}"),
        };
        assert!(is_non_public_address(&address), "{address}");
    }
    for value in ["8.8.8.8", "2606:4700:4700::1111"] {
        let address = match value.parse::<IpAddr>() {
            Ok(address) => address,
            Err(error) => panic!("固定测试地址无效 {value}: {error}"),
        };
        assert!(!is_non_public_address(&address), "{address}");
    }
}

#[tokio::test]
async fn rejects_non_http_schemes_and_literal_private_addresses() {
    for url in ["ftp://8.8.8.8/model", "file://8.8.8.8/model"] {
        assert!(
            matches!(
                validate_url(url).await,
                Err(crate::error::DownloadError::InvalidUrl(_))
            ),
            "{url}"
        );
    }
    for url in [
        "http://127.0.0.1/model",
        "https://10.1.2.3/model",
        "http://169.254.1.1/model",
        "http://[::1]/model",
    ] {
        let result = validate_url(url).await;
        assert!(
            matches!(
                result,
                Err(crate::error::DownloadError::UnsafeTargetAddress)
            ),
            "{url}: {result:?}"
        );
    }
}

#[test]
fn resolved_address_failures_keep_dns_and_security_causes_separate() {
    assert!(matches!(
        validate_resolved_addresses(&[]),
        Err(crate::error::DownloadError::DnsResolutionFailed(_))
    ));
    assert!(matches!(
        validate_resolved_addresses(&["127.0.0.1".parse().expect("固定 IPv4")]),
        Err(crate::error::DownloadError::UnsafeTargetAddress)
    ));
    assert!(validate_resolved_addresses(&["8.8.8.8".parse().expect("固定 IPv4")]).is_ok());
}
