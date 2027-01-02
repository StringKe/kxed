use super::large_futures::failures;
use std::path::Path;

#[test]
fn rejects_allow_large_futures_in_all_attribute_forms() {
    let lines = [
        "#![allow(clippy::large_futures)]",
        "#[allow(dead_code, clippy::large_futures)]",
        "#[allow(",
        "    clippy::large_futures,",
        "    reason = \"still forbidden with allow\",",
        ")]",
        "#[cfg_attr(test, allow(clippy::large_futures))]",
        "async fn big() {}",
    ];
    let found = failures(Path::new("crates/kxed/src/server/mod.rs"), &lines);
    assert_eq!(found.len(), 4, "{found:?}");
    assert!(found[0].contains(":1: forbidden `allow(clippy::large_futures)`"));
    assert!(found[1].contains(":2: forbidden `allow(clippy::large_futures)`"));
    assert!(found[2].contains(":3: forbidden `allow(clippy::large_futures)`"));
    assert!(found[3].contains(":7: forbidden `allow(clippy::large_futures)`"));
}

#[test]
fn rejects_expect_large_futures_without_non_empty_reason() {
    let lines = [
        "#[expect(clippy::large_futures)]",
        "async fn missing_reason() {}",
        "#[expect(clippy::large_futures, reason = \"   \")]",
        "async fn blank_reason() {}",
        "#[expect(",
        "    clippy::large_futures,",
        "    reason = r#\"\"#,",
        ")]",
        "async fn empty_raw_reason() {}",
    ];
    let found = failures(Path::new("crates/runtime/src/worker.rs"), &lines);
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found[0].contains(":1: `expect(clippy::large_futures)` requires a non-empty `reason"));
    assert!(found[1].contains(":3: `expect(clippy::large_futures)` requires a non-empty `reason"));
    assert!(found[2].contains(":5: `expect(clippy::large_futures)` requires a non-empty `reason"));
}

#[test]
fn accepts_expect_with_reason_comments_strings_and_other_lints() {
    let lines = [
        "// #[allow(clippy::large_futures)]",
        "/* #[allow(clippy::large_futures)] */",
        "const DOC: &str = \"#[allow(clippy::large_futures)]\";",
        "const RAW: &str = r#\"#[expect(clippy::large_futures)]\"#;",
        "#[allow(clippy::too_many_arguments)]",
        "#[expect(clippy::large_futures, reason = \"cold process bootstrap; inner branches boxed\")]",
        "#[expect(",
        "    clippy::large_futures,",
        "    reason = r#\"one-shot CLI command\"#,",
        ")]",
        "async fn ok() {}",
    ];
    let found = failures(Path::new("crates/kxed/src/app/mod.rs"), &lines);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn ignores_third_party_and_non_rust_files() {
    let lines = ["#![allow(clippy::large_futures)]"];
    assert!(failures(Path::new("third_party/fred/src/lib.rs"), &lines).is_empty());
    assert!(failures(Path::new("docs/guide/async.md"), &lines).is_empty());
}
