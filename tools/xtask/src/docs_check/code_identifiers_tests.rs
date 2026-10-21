use super::code_identifiers::{check, identifiers, is_identifier, is_scanned, test_text};
use super::removed_names::Matcher;
use super::renames::INTERNAL;
use super::rust_text::code_only;
use std::collections::BTreeSet;

const NAMES: &[(&str, &str)] = &[
    ("durable_skipped", "durable_skip"),
    ("tombstone_evicted", "tombstone_evictions"),
    ("TableQueryOld", "TableQuery"),
    ("decl", "registration"),
    ("跨进程身份", "跨进程声明名"),
];

fn found(path: &str, source: &str) -> Vec<String> {
    let names = identifiers(NAMES);
    check(&Matcher::new(&names).unwrap(), path, &code_only(source))
}

#[test]
fn only_identifier_shaped_names_are_matched_in_code() {
    for name in [
        "durable_skipped",
        "TableQueryOld",
        "KXED_CONFIG_CHECK",
        "_private",
    ] {
        assert!(is_identifier(name), "{name}");
    }
    for name in [
        "decl",
        "decls",
        "mode",
        "a_b",
        "Output",
        "Entry::Decl",
        "require_state::<FlyAccounts>",
        "跨进程身份",
        "lease TTL",
    ] {
        assert!(!is_identifier(name), "{name}");
    }
    let names: Vec<&str> = identifiers(NAMES)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        ["durable_skipped", "tombstone_evicted", "TableQueryOld"]
    );
}

#[test]
fn a_renamed_field_is_reported_in_code_but_not_in_comments_or_strings() {
    let source = "fn record(&self) {\n    self.durable_skipped.fetch_add(1);\n    // durable_skipped 已改名\n    let text = \"durable_skipped\";\n    let current = self.durable_skip;\n}\n";
    let path = "capabilities/event/src/metrics/mod.rs";
    assert_eq!(
        found(path, source),
        [format!(
            "{path}:2: uses the renamed identifier `durable_skipped`; write `durable_skip`"
        )]
    );
}

#[test]
fn comments_and_strings_of_tests_are_checked_against_the_whole_list() {
    let source = "// 跨进程身份 已改名\nfn case() {\n    let log = \"durable_skipped\";\n    let current = \"durable_skip\";\n}\n";
    let matcher = Matcher::new(NAMES).unwrap();
    let path = "capabilities/event/tests/naming.rs";
    let failures = test_text(&matcher, path, source);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].starts_with(&format!("{path}:1:")));
    assert!(failures[1].starts_with(&format!("{path}:3:")));
    assert!(test_text(&matcher, "capabilities/event/src/contract.rs", source).is_empty());
}

#[test]
fn identifiers_match_whole_words_only() {
    let source = "let a = metrics.ask_cancel_tombstone_evicted;\nlet b = tombstone_evicted(&metrics, \"pending\");\nlet c = record_durable_skipped_total;\nlet d: TableQueryOlder = x;\n";
    let path = "capabilities/task/tests/integration/cron_tombstone.rs";
    let failures = found(path, source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with(&format!(
        "{path}:2: uses the renamed identifier `tombstone_evicted`"
    )));
}

#[test]
fn inline_test_modules_are_scanned() {
    let source = "#[cfg(test)]\nmod tests {\n    fn helper() -> u64 {\n        tombstone_evicted()\n    }\n}\n";
    let failures = found("crates/x/src/lib.rs", source);
    assert_eq!(failures.len(), 1);
    assert!(failures[0].starts_with("crates/x/src/lib.rs:4:"));
}

#[test]
fn comments_and_strings_of_inline_test_modules_are_checked() {
    let source = "// 跨进程身份 由 removed_names 报\nfn live() {}\n#[cfg(test)]\nmod tests {\n    // 跨进程身份\n    const LOG: &str = \"durable_skipped\";\n}\n";
    let matcher = Matcher::new(NAMES).unwrap();
    let path = "capabilities/event/src/service/publish.rs";
    let failures = test_text(&matcher, path, source);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].starts_with(&format!("{path}:5:")));
    assert!(failures[1].starts_with(&format!("{path}:6:")));
}

#[test]
fn tests_are_scanned_but_upstream_copies_and_the_rename_tables_are_not() {
    for path in [
        "crates/fabric/src/handle/tests/ask_cancel.rs",
        "capabilities/task/tests/support/cron/mod.rs",
        "plugins/seaorm/src/release_tests.rs",
        "crates/core/src/handler/error/tests.rs",
        "crates/kxed/src/lib.rs",
        "fuzz/src/lib.rs",
        "tools/xtask/src/code_shape/mod.rs",
    ] {
        assert!(is_scanned(path), "{path}");
    }
    for path in [
        "third_party/fred/src/lib.rs",
        "tools/xtask/src/docs_check/renames/internal.rs",
        "tools/xtask/src/docs_check/code_identifiers_tests.rs",
        ".claude/worktrees/x/src/lib.rs",
        "docs/SPEC.md",
    ] {
        assert!(!is_scanned(path), "{path}");
    }
}

#[test]
fn every_internal_name_is_registered_once() {
    let mut seen = BTreeSet::new();
    for (name, current) in INTERNAL {
        assert!(seen.insert(*name), "`{name}` is registered twice");
        assert_ne!(name, current, "`{name}` must name its current form");
    }
    assert!(identifiers(INTERNAL)
        .iter()
        .any(|(name, _)| *name == "silent_session_reaped"));
}
