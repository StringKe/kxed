use super::{audit_path, is_owned, is_source_file, near_limit, repository_files, validate_args};
use crate::code_shape::{comments, css_logical, css_media, css_tokens, limits, waits};
use crate::support;
use std::path::{Path, PathBuf};
use tempfile::tempdir;

#[test]
fn rejects_more_than_350_physical_lines() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("large.rs");
    std::fs::write(&path, "let value = 1;\n".repeat(351)).unwrap();
    let (lines, failures) = audit_path(&path).unwrap();
    assert_eq!(lines, 351);
    assert!(failures.iter().any(|failure| failure.contains("351 lines")));

    let test_path = directory.path().join("large_tests.rs");
    std::fs::write(&test_path, "let value = 1;\n".repeat(380)).unwrap();
    let (test_lines, test_failures) = audit_path(&test_path).unwrap();
    assert_eq!(test_lines, 380);
    assert!(test_failures.is_empty(), "{test_failures:?}");
}

#[test]
fn stylesheets_have_no_line_limit() {
    let directory = tempdir().unwrap();
    for (name, rejected) in [("large.css", false), ("large.ts", true), ("large.rs", true)] {
        let path = directory.path().join(name);
        std::fs::write(&path, "let value = 1;\n".repeat(351)).unwrap();
        let (_, failures) = audit_path(&path).unwrap();
        let reported = failures.iter().any(|failure| failure.contains("351 lines"));
        assert_eq!(reported, rejected, "{name}: {failures:?}");
    }
}

#[test]
fn files_from_300_to_350_lines_are_listed_longest_first() {
    let sizes = [
        ("b.rs", 300),
        ("c.rs", 299),
        ("a.rs", 350),
        ("d.rs", 351),
        ("e.rs", 345),
        ("a2.rs", 300),
    ]
    .map(|(path, lines)| (PathBuf::from(path), lines));
    let listed: Vec<_> = near_limit(sizes.to_vec())
        .into_iter()
        .map(|(path, lines)| (path.display().to_string(), lines))
        .collect();
    let expected = [("a.rs", 350), ("e.rs", 345), ("a2.rs", 300), ("b.rs", 300)];
    assert_eq!(
        listed,
        expected.map(|(path, lines)| (path.to_owned(), lines))
    );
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
    assert!(!is_owned(
        "plugins/rpc-ts/client/tests/generated/kxed-rpc.ts"
    ));
    assert!(!is_owned("crates/plugins/tests/generated/kxed-vite.ts"));
    assert!(!is_owned("examples/web-spa/web/src/kxed-rpc.ts"));
    assert!(!is_owned("examples/web-spa/web/kxed-vite.ts"));
    assert!(is_owned("examples/web-spa/web/src/main.ts"));
    assert!(is_owned("plugins/rpc-ts/client/tests/generated.test.ts"));
}

/// 样式规则按目录前缀选文件，前缀与真实目录对不上时不报错，只是一个文件也不查。
#[test]
fn livecell_css_rules_cover_every_source_file_and_skip_the_copies() {
    let root = support::workspace_root();
    let styles: Vec<PathBuf> = repository_files(&root)
        .unwrap()
        .into_iter()
        .filter_map(|path| path.strip_prefix(&root).ok().map(Path::to_path_buf))
        .filter(|path| {
            path.starts_with("crates/livecell")
                && !path.starts_with("crates/livecell/tests")
                && path.extension().is_some_and(|extension| extension == "css")
        })
        .collect();
    assert!(!styles.is_empty());
    for path in styles {
        let found = css_logical::failures(&path, &["margin-left: 0;"]);
        assert_eq!(found.len(), 1, "{}", path.display());
    }
    let menu = Path::new("crates/livecell/web/src/components/menu/menu.css");
    assert!(root.join(menu).is_file());
    assert_eq!(css_tokens::failures(menu, &["color: #fff;"]).len(), 1);
    assert_eq!(
        css_media::failures(menu, &["@media (max-width: 36rem) {"]).len(),
        1
    );
    assert!(!is_owned("crates/livecell/assets/menu.css"));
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
    assert!(
        comments::failures(Path::new("claim.lua"), &lines, 3)
            .iter()
            .any(|failure| failure.contains("4 lines"))
    );
    assert!(!comments::failures(Path::new("claim.lua"), &["--[[ unclosed"], 3).is_empty());
    assert!(
        comments::failures(
            Path::new("claim.lua"),
            &["local text = '--[[ ignored'", "return text"],
            3
        )
        .is_empty()
    );
}

#[test]
fn the_shared_test_limits_are_defined_once() {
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

#[test]
fn renamed_copies_of_shared_limits_are_rejected_in_test_directories() {
    let lines = [
        "const SETTLE: Duration = Duration::from_secs(30);",
        "pub(super) const KEPT: std::time::Duration =",
        "    std::time::Duration::from_millis(3_600_000);",
        "const SLACK: Duration = Duration::from_secs(2);",
        "const DERIVED: Duration = UNTESTED_LEASE;",
    ];
    let failures = limits::failures(Path::new("capabilities/x/tests/store/retention.rs"), &lines);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].contains(
        ":1: SETTLE copies the value of shared test limit STORAGE_SETTLE or UNTESTED_DEADLINE"
    ));
    assert!(failures[1].contains(":2: KEPT copies the value of shared test limit UNTESTED_LEASE"));
    for path in ["crates/x/src/runtime.rs", "crates/x/src/service/tests.rs"] {
        assert!(limits::failures(Path::new(path), &lines).is_empty());
    }
}

#[test]
fn literal_timeouts_around_settled_waits_are_rejected_in_test_directories() {
    let lines = [
        "let outcome = tokio::time::timeout(Duration::from_secs(5), settled(&task))",
        "let outcome = tokio::time::timeout(std::time::Duration::from_millis(900), settled(&task))",
        "let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&task))",
        "let bounded = tokio::time::timeout(geometric_midpoint(fast, slow), settled(&task))",
        "let probe = tokio::time::timeout(Duration::from_millis(50), task.result())",
    ];
    let failures = limits::failures(Path::new("capabilities/x/tests/linked.rs"), &lines);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].contains(":1: waits for a task outcome under a literal timeout"));
    assert!(failures[1].contains(":2: waits for a task outcome under a literal timeout"));
    assert!(limits::failures(Path::new("capabilities/x/src/linked.rs"), &lines).is_empty());
}

#[test]
fn literal_wait_durations_are_rejected_in_test_directories() {
    let lines = [
        "    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);",
        "let gone = Instant::now() + std::time::Duration::from_millis(1_500);",
        "let reply = tokio::time::timeout(Duration::from_secs(5), socket.next())",
        "match timeout(std::time::Duration::from_millis(2_500), task).await {",
        "let rejected = tokio::time::timeout(",
        "    Duration::from_secs(1),",
        "let event = receiver.recv_timeout(Duration::from_secs(2));",
        "    .recv_timeout(std::time::Duration::from_millis(1_000))",
        "let deadline = tokio::time::Instant::now() + EVENT_LIMIT;",
        "let quiet = Instant::now() + Duration::from_millis(300);",
        "let probe = tokio::time::timeout(Duration::from_millis(200), socket.next())",
        "let reply = tokio::time::timeout(EVENT_LIMIT, socket.next())",
        "let bounded = timeout(geometric_midpoint(fast, slow), task)",
        "let closed = tokio::time::timeout(QUIET_WINDOW, socket.next())",
        "    .shutdown_by(Instant::now() + Duration::from_secs(1))",
        "manager.set_shutdown_timeout(Duration::from_secs(3));",
        "let options = options().with_timeout(Duration::from_secs(1));",
        "let event = receiver.recv_timeout(EVENT_LIMIT);",
        "let _ = applied.recv_timeout(Duration::from_millis(500));",
    ];
    for path in [
        "crates/x/tests/integration/wait.rs",
        "crates/x/src/runtime/tests.rs",
        "crates/x/src/storage/gate_tests.rs",
    ] {
        let failures = waits::failures(Path::new(path), &lines);
        let flagged: Vec<_> = failures
            .iter()
            .map(|failure| failure.split(':').nth(1).unwrap())
            .collect();
        assert_eq!(
            flagged,
            ["1", "2", "3", "4", "5", "7", "8"],
            "{path}: {failures:?}"
        );
        assert!(
            failures[0]
                .contains("waits under a literal duration; use kxed_core::testing::EVENT_LIMIT")
        );
    }
    for path in [
        "crates/x/src/runtime.rs",
        "crates/x/src/contests.rs",
        "tests/repo/fixtures/consumer/tests/serve.rs",
        "crates/x/tests/fixture.toml",
    ] {
        assert!(
            waits::failures(Path::new(path), &lines).is_empty(),
            "{path}"
        );
    }
}

#[test]
fn the_shared_limit_table_matches_the_canonical_definitions() {
    let source =
        std::fs::read_to_string(crate::support::workspace_root().join(limits::CANONICAL)).unwrap();
    let lines: Vec<_> = source.lines().collect();
    let defined: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| limits::duration_const(line, lines.get(index + 1).copied()))
        .collect();
    assert_eq!(defined, limits::SHARED);
}
