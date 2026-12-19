#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "测试源码静态守护，断言失败即阻止默认用户数据库回归。"
)]

use std::{fs, path::Path};

fn code_without_line_comments(source: &str) -> String {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_no_default_database_factory(path: &Path) {
    let source = fs::read_to_string(path).expect("read database test source");
    let code = code_without_line_comments(&source);
    let direct_constructor = ["Database::new()", ".await"].concat();
    let convenience_factory = ["create_default_database()", ".await"].concat();
    assert!(
        !code.contains(&direct_constructor),
        "{} opens the developer's default database directly; use support::create_test_database",
        path.display()
    );
    assert!(
        !code.contains(&convenience_factory),
        "{} opens the developer's default database directly; use support::create_test_database",
        path.display()
    );
}

#[test]
fn database_integration_tests_never_open_the_developers_default_database() {
    let tests_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    for entry in fs::read_dir(&tests_dir).expect("read database tests directory") {
        let path = entry.expect("read database test entry").path();
        if path.extension().and_then(|extension| extension.to_str()) == Some("rs")
            && path.file_name().and_then(|name| name.to_str()) != Some("no_default_database.rs")
        {
            assert_no_default_database_factory(&path);
        }
    }
}
