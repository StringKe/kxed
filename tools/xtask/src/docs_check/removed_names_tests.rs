use super::removed_names::{after_blocks, check, doc_lines, is_production_rust, REMOVED};

fn found(path: &str, source: &str) -> Vec<String> {
    check(REMOVED, &[(path.to_owned(), source.to_owned())])
}

fn names(failures: &[String]) -> Vec<&str> {
    failures
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap())
        .collect()
}

#[test]
fn a_removed_name_is_reported_with_its_replacement() {
    let failures = found(
        "docs/A.md",
        "# 存储\n\n`TaskService::submit_in` 做同样的校验。\n",
    );
    assert_eq!(failures.len(), 1);
    assert!(failures[0].starts_with("docs/A.md:3: mentions the removed API `submit_in`"));
    assert!(failures[0].ends_with("write `ctx.submit(task).within(&txn)`"));
}

#[test]
fn identifiers_match_whole_words_only() {
    let current =
        "`TaskOptionsError` 仍公开，`EmitError` 与 `ctx.submit(task).at(t)` 是现行写法。\n";
    assert_eq!(found("docs/SPEC.md", current), Vec::<String>::new());
    let stale = "旧写法 TaskOptions::default() 与 kxed_core::retry_class 已删除。\n";
    let failures = found("docs/SPEC.md", stale);
    assert_eq!(names(&failures), ["TaskOptions", "retry_class"]);
}

#[test]
fn literal_phrases_and_alert_rules_are_checked() {
    let rules = "description: Change the code to emit_durable or emit_durable_in.\n";
    let failures = found("deploy/observability/prometheus-delivery.yaml", rules);
    assert_eq!(names(&failures), ["emit_durable_in", "emit_durable"]);
    let prose = "工作目录的 kxed.toml 与 config/<env>.toml。\n";
    let failures = found("docs/SPEC.md", prose);
    assert_eq!(names(&failures), ["kxed.toml", "config/<env>.toml"]);
}

#[test]
fn alert_descriptions_cannot_point_at_the_removed_declaration_version() {
    let rules =
        "description: Calls return NoRoute instead of being decoded; bump the identity version.\n";
    let failures = found("deploy/observability/prometheus-service.yaml", rules);
    assert_eq!(
        names(&failures),
        [
            "identity version",
            "return NoRoute instead of being decoded"
        ]
    );
    let current = "description: Tasks whose name matches no registered declaration.\n";
    let path = "deploy/observability/prometheus-delivery.yaml";
    assert_eq!(found(path, current), Vec::<String>::new());
}

#[test]
fn a_retired_qualified_method_does_not_block_a_live_namesake() {
    let live = "`LiveErrorKind::is_retryable` 判定 Livecell 错误能否重发。\n";
    assert_eq!(found("docs/LIVECELL.md", live), Vec::<String>::new());
    let stale = "旧写法 `CallFailure::is_retryable` 与 `ResidentError::is_retryable`。\n";
    let failures = found("docs/SPEC.md", stale);
    assert_eq!(
        names(&failures),
        ["CallFailure::is_retryable", "ResidentError::is_retryable"]
    );
}

#[test]
fn plugin_context_state_is_retired_while_handler_state_stays() {
    let live = "`AppCtx::state::<T>()` 与 `PluginRun::require_state::<T>()`。\n";
    assert_eq!(found("docs/PLUGIN.md", live), Vec::<String>::new());
    let stale = "在 `PluginRun::state::<T>()` 里读取。\n";
    assert_eq!(names(&found("docs/PLUGIN.md", stale)), ["PluginRun::state"]);
}

#[test]
fn the_renamed_config_rule_is_caught_without_the_app_prefix() {
    let live = "`config_rule(\\|config\\| ..)` 与 `uses_config::<S>()`；`provide_with` 与 `config_rule` 的闭包；`#[derive(ConfigSection)]` 的 `check` 函数。\n";
    assert_eq!(found("docs/SPEC.md", live), Vec::<String>::new());
    let stale = "| `check(\\|config\\| ..)` | 判定 |\n`provide_with` 与 `check` 的闭包。\n`provide_with`、`check`、`cron`\n";
    assert_eq!(found("docs/SPEC.md", stale).len(), 3);
    let rustdoc = "/// 例如 `app.check(|config| Ok(()))`。\n";
    assert_eq!(found("src/app.rs", rustdoc).len(), 1);
}

#[test]
fn upgrading_checks_only_the_blocks_readers_copy() {
    let source = "## call-retry\n\n删除 `CallRetry::idempotent()`。\n\n改前：\n\n```rust\nlet retry = CallRetry::idempotent();\n```\n\n改后：\n\n```rust\nlet retry = CallRetry::new(3).idempotent();\nlet old = AxumRouter::new();\n```\n";
    let failures = found("docs/UPGRADING.md", &after_blocks(source));
    assert_eq!(failures.len(), 1);
    assert!(failures[0].starts_with("docs/UPGRADING.md:15: mentions the removed API `AxumRouter`"));
}

#[test]
fn rustdoc_lines_keep_their_line_numbers_and_code_is_ignored() {
    let source = "use a::AxumRouter;\n\n  /// 见 [`AxumRouter`]。\n//! 见 TaskOptions。\n";
    let failures = found("src/router.rs", &doc_lines(source));
    assert_eq!(failures.len(), 2);
    assert!(failures[0].starts_with("src/router.rs:3: mentions the removed API `AxumRouter`"));
    assert!(failures[1].starts_with("src/router.rs:4: mentions the removed API `TaskOptions`"));
}

#[test]
fn only_production_rust_files_are_scanned() {
    for path in [
        "crates/kxed/src/protocol/router.rs",
        "plugins/livecell/fly/src/lib.rs",
        "benchmark/gates/src/main.rs",
    ] {
        assert!(is_production_rust(path), "{path}");
    }
    for path in [
        "crates/kxed/tests/integration/main.rs",
        "tests/runtime/src/lib.rs",
        "plugins/seaorm/src/release_tests.rs",
        "plugins/seaorm/src/tests/log.rs",
        "crates/core/src/handler/error/tests.rs",
        "third_party/fred/src/lib.rs",
        "tools/xtask/src/docs_check/removed_names.rs",
        "fuzz/src/lib.rs",
        "docs/SPEC.md",
    ] {
        assert!(!is_production_rust(path), "{path}");
    }
}
