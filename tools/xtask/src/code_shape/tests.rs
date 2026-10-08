use super::{audit_path, is_owned, is_source_file, validate_args};
use crate::code_shape::{comments, limits};
use std::path::Path;
use tempfile::tempdir;

#[test]
fn rejects_more_than_350_physical_lines() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("large.rs");
    std::fs::write(&path, "let value = 1;\n".repeat(351)).unwrap();
    let failures = audit_path(&path).unwrap();
    assert!(failures.iter().any(|failure| failure.contains("351 lines")));
}

#[test]
fn accepts_three_comment_lines() {
    let lines = ["// one", "// two", "// three", "fn main() {}"];
    assert!(comments::failures(Path::new("sample.rs"), &lines, 3).is_empty());
}

#[test]
fn rejects_mixed_contiguous_comment_styles() {
    let lines = ["// one", "// two", "// three", "/* four", "five", "six */"];
    let failures = comments::failures(Path::new("sample.rs"), &lines, 3);
    assert!(failures.iter().any(|failure| failure.contains("6 lines")));
}

#[test]
fn rejects_long_css_block_comment() {
    let lines = ["/* one", "two", "three", "four */"];
    let failures = comments::failures(Path::new("sample.css"), &lines, 3);
    assert!(failures.iter().any(|failure| failure.contains("4 lines")));
}

#[test]
fn blank_line_separates_comment_blocks() {
    let lines = [
        "// one", "// two", "// three", "", "/* one", "two", "three */",
    ];
    assert!(comments::failures(Path::new("sample.rs"), &lines, 3).is_empty());
}

#[test]
fn shebang_is_not_a_comment_line() {
    let lines = ["#!/bin/sh", "# one", "# two", "# three"];
    assert!(comments::failures(Path::new("runner"), &lines, 3).is_empty());
}

#[test]
fn source_file_variants_are_in_scope() {
    let directory = tempdir().unwrap();
    let docker = directory.path().join("Dockerfile.dev");
    let container = directory.path().join("Containerfile");
    let runner = directory.path().join("runner");
    let markdown = directory.path().join("README.md");
    std::fs::write(&docker, "FROM scratch\n").unwrap();
    std::fs::write(&container, "FROM scratch\n").unwrap();
    std::fs::write(&runner, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::write(&markdown, "# Documentation\n").unwrap();
    assert!(is_source_file(&docker));
    assert!(is_source_file(&container));
    assert!(is_source_file(&runner));
    assert!(is_source_file(Path::new("claim.lua")));
    assert!(!is_source_file(&markdown));
}

#[test]
fn package_manager_lockfiles_are_generated_data() {
    for name in ["npm-shrinkwrap.json", "package-lock.json", "pnpm-lock.yaml"] {
        assert!(!is_source_file(Path::new(name)));
    }
}

#[test]
fn patched_upstream_crates_and_vendored_assets_are_not_audited() {
    assert!(!is_owned("third_party/fred/src/modules/inner.rs"));
    assert!(!is_owned(
        "plugins/livecell/engine/assets/vendor/alpine-csp.min.js"
    ));
    assert!(is_owned("plugins/redis/src/config.rs"));
    assert!(is_owned("docs/third_party/example.rs"));
    assert!(is_owned("plugins/livecell/engine/assets/theme.js"));
}

#[test]
fn accepts_no_scope_arguments() {
    assert!(validate_args(&[]).is_ok());
    assert!(validate_args(&["all".into()]).is_err());
    assert!(validate_args(&["product".into()]).is_err());
}

#[test]
fn comment_markers_inside_code_are_not_blocks() {
    let lines = [
        "let block = \"/*\";",
        "let line = \"//\";",
        "let value = 1;",
    ];
    assert!(comments::failures(Path::new("sample.rs"), &lines, 3).is_empty());
}

#[test]
fn rejects_inline_block_comment_over_four_lines() {
    let lines = ["let value = 1; /* one", "two", "three", "four */"];
    let failures = comments::failures(Path::new("sample.rs"), &lines, 3);
    assert!(failures.iter().any(|failure| failure.contains("4 lines")));
}

#[test]
fn rejects_inline_line_comment_continuation() {
    let lines = ["let value = 1; // one", "// two", "// three", "// four"];
    let failures = comments::failures(Path::new("sample.rs"), &lines, 3);
    assert!(failures.iter().any(|failure| failure.contains("4 lines")));
}

#[test]
fn rejects_inline_hash_comment_continuation() {
    let lines = ["value = 1  # one", "# two", "# three", "# four"];
    let failures = comments::failures(Path::new("sample.py"), &lines, 3);
    assert!(failures.iter().any(|failure| failure.contains("4 lines")));
}

#[test]
fn fenced_rustdoc_examples_do_not_use_the_comment_budget() {
    let lines = [
        "/// one",
        "/// ```",
        "/// let a = 1;",
        "/// let b = 2;",
        "/// let c = 3;",
        "/// ```",
        "/// two",
        "//! three",
        "fn main() {}",
    ];
    assert!(comments::failures(Path::new("sample.rs"), &lines, 3).is_empty());
}

#[test]
fn prose_around_a_rustdoc_fence_still_counts_as_one_block() {
    let lines = [
        "/// one",
        "/// two",
        "/// ```",
        "/// let a = 1;",
        "/// ```",
        "/// three",
        "/// four",
        "fn main() {}",
    ];
    let failures = comments::failures(Path::new("sample.rs"), &lines, 3);
    assert!(failures.iter().any(|failure| failure.contains("4 lines")));
}

#[test]
fn plain_line_comment_fences_still_count() {
    let lines = ["// ```", "// one", "// two", "// ```", "fn main() {}"];
    let failures = comments::failures(Path::new("sample.rs"), &lines, 3);
    assert!(failures.iter().any(|failure| failure.contains("4 lines")));
}

#[test]
fn lua_line_comments_share_the_comment_budget() {
    let lines = ["-- one", "-- two", "-- three", "-- four", "return 1"];
    let failures = comments::failures(Path::new("claim.lua"), &lines, 3);
    assert!(failures.iter().any(|failure| failure.contains("4 lines")));
}

#[test]
fn lua_long_comments_include_delimited_body_lines() {
    let lines = [
        "local value = 1 --[=[ one",
        "two",
        "three",
        "four ]=] return value",
    ];
    assert!(comments::failures(Path::new("claim.lua"), &lines, 3)
        .iter()
        .any(|failure| failure.contains("4 lines")));
    assert!(!comments::failures(Path::new("claim.lua"), &["--[[ unclosed"], 3).is_empty());
    assert!(comments::failures(
        Path::new("claim.lua"),
        &["local text = '--[[ ignored'", "return text"],
        3
    )
    .is_empty());
}

#[test]
fn shared_test_limits_are_defined_once() {
    let copy = format!("pub(super) {} EVENT_LIMIT: Duration = LIMIT;", "const");
    let literal = format!("let limit = Duration::from_secs({});", 55);
    let derived = format!("{} EVENT_LIMIT_SECS: u64 = 1;", "const");
    let lines = [copy.as_str(), literal.as_str(), derived.as_str()];
    let failures = limits::failures(Path::new("crates/x/tests/wait.rs"), &lines);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].contains(":1: redefines shared test limit EVENT_LIMIT"));
    assert!(failures[1].contains(":2: copies the EVENT_LIMIT value"));
    for path in ["crates/core/src/testing/limits.rs", "crates/x/README.toml"] {
        assert!(limits::failures(Path::new(path), &lines).is_empty());
    }
    let storage = format!("{} STORAGE_SETTLE : Duration = LIMIT;", "const");
    assert_eq!(
        limits::failures(Path::new("a.rs"), &[storage.as_str()]).len(),
        1
    );
}
