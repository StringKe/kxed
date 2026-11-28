use crate::code_shape::layout::{paired_failures, renamed_path_modules};
use std::path::Path;

fn names(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|path| (*path).to_owned()).collect()
}

#[test]
fn a_module_file_beside_its_submodule_directory_is_rejected() {
    let tracked = names(&[
        "plugins/search/Cargo.toml",
        "plugins/search/src/lib.rs",
        "plugins/search/src/http.rs",
        "plugins/search/src/http/transport.rs",
        "plugins/search/src/sync/progress.rs",
        "plugins/search/src/sync/progress/seq/mod.rs",
        "plugins/search/src/tests/store.rs",
        "plugins/search/src/tests/store/case.rs",
        "plugins/search/tests/search/main.rs",
        "plugins/search/tests/search/clickhouse.rs",
        "plugins/search/tests/search/clickhouse/bulk.rs",
    ]);
    let failures = paired_failures(&tracked);
    let flagged: Vec<_> = failures
        .iter()
        .map(|failure| failure.split(':').next().unwrap())
        .collect();
    assert_eq!(
        flagged,
        [
            "plugins/search/src/http.rs",
            "plugins/search/src/sync/progress.rs",
            "plugins/search/src/tests/store.rs",
            "plugins/search/tests/search/clickhouse.rs",
        ],
        "{failures:?}"
    );
    assert!(
        failures[0].contains("move it to plugins/search/src/http/mod.rs"),
        "{failures:?}"
    );
}

#[test]
fn target_roots_mod_rs_entries_and_non_rust_directories_pass() {
    let tracked = names(&[
        "capabilities/resident/Cargo.toml",
        "capabilities/resident/tests/claim.rs",
        "capabilities/resident/tests/claim/predecessor.rs",
        "capabilities/task/Cargo.toml",
        "capabilities/task/src/storage/redis/scripts.rs",
        "capabilities/task/src/storage/redis/scripts/claim.lua",
        "crates/kxed/Cargo.toml",
        "crates/kxed/src/mailbox/dispatch/mod.rs",
        "crates/kxed/src/mailbox/dispatch/reroute_tests.rs",
        "crates/kxed/src/bin/serve.rs",
        "crates/kxed/src/bin/serve/args.rs",
        "crates/kxed/benches/load.rs",
        "crates/kxed/benches/load/fixture.rs",
        "tests/repo/fixtures/consumer/src/app.rs",
        "tests/repo/fixtures/consumer/src/app/routes.rs",
    ]);
    let failures = paired_failures(&tracked);
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn a_tests_directory_outside_a_package_root_is_a_module() {
    let tracked = names(&[
        "crates/kxed/Cargo.toml",
        "crates/kxed/tests/residents/main.rs",
        "crates/kxed/tests/residents/shutdown_budget_matrix.rs",
        "crates/kxed/tests/residents/shutdown_budget_matrix/remote_caller.rs",
    ]);
    let failures = paired_failures(&tracked);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].starts_with("crates/kxed/tests/residents/shutdown_budget_matrix.rs:1:"));
}

#[test]
fn a_path_attribute_that_renames_its_module_is_rejected() {
    let lines = [
        "#[path = \"../support/app_context.rs\"]",
        "mod business;",
        "#[path = \"../support/mod.rs\"]",
        "mod support;",
        "#[path = \"ui/pass/facade_surface.rs\"]",
        "#[allow(dead_code)]",
        "mod facade_surface;",
        "#[path = \"../storage_sql/graph_service/support.rs\"]",
        "pub(super) mod support;",
        "#[path = \"../storage_sql/identity/mod.rs\"] mod renamed;",
        "// `#[path]` 指回共享目录。",
    ];
    let failures = renamed_path_modules(
        Path::new("capabilities/task/tests/integration/app_context.rs"),
        &lines,
    );
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(failures[0].contains("app_context.rs:1: #[path = \"../support/app_context.rs\"] declares mod business; name the module app_context"), "{failures:?}");
    assert!(failures[1].contains(":10: #[path = \"../storage_sql/identity/mod.rs\"] declares mod renamed; name the module identity"), "{failures:?}");
    for path in [
        "capabilities/task/tests/integration/app_context.toml",
        "tests/repo/fixtures/consumer/src/main.rs",
    ] {
        assert!(
            renamed_path_modules(Path::new(path), &lines).is_empty(),
            "{path}"
        );
    }
}
