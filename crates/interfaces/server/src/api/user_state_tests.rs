#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_types,
    reason = "测试使用临时文件验证私有状态保存边界。"
)]

use super::{prepare_client_state_directory, write_private_client_state};
use tempfile::TempDir;

#[test]
fn client_state_directory_and_file_are_owner_only_on_unix() {
    let root = TempDir::new().expect("create temporary root");
    let directory = root.path().join("BurnCloud");
    prepare_client_state_directory(&directory).expect("prepare private state directory");
    let file = directory.join("client_state.json");
    write_private_client_state(&file, b"{\"test\":true}").expect("write private state");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&directory)
                .expect("directory metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&file)
                .expect("file metadata")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    assert_eq!(
        std::fs::read(&file).expect("read private state"),
        b"{\"test\":true}"
    );
}
