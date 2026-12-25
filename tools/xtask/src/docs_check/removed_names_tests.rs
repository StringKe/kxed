use super::removed_names::{chained, check, is_production_rust, is_scanned, legacy_prose};
use super::renames::{INTERNAL, REMOVED, renames};
use super::rust_text::comments_and_strings;

fn found(path: &str, source: &str) -> Vec<String> {
    check(REMOVED, &[(path.to_owned(), source.to_owned())]).unwrap()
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
    assert_eq!(
        found("docs/reference/SPEC.md", current),
        Vec::<String>::new()
    );
    let stale = "旧写法 TaskOptions::default() 与 kxed_core::retry_class 已删除。\n";
    let failures = found("docs/reference/SPEC.md", stale);
    assert_eq!(names(&failures), ["TaskOptions", "retry_class"]);
}

#[test]
fn literal_phrases_and_alert_rules_are_checked() {
    let rules = "description: Change the code to emit_durable or emit_durable_in.\n";
    let failures = found("deploy/observability/prometheus-delivery.yaml", rules);
    assert_eq!(names(&failures), ["emit_durable_in", "emit_durable"]);
    let prose = "工作目录的 kxed.toml 与 config/<env>.toml。\n";
    let failures = found("docs/reference/SPEC.md", prose);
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
    assert_eq!(
        found("plugins/livecell/engine/docs/LIVECELL.md", live),
        Vec::<String>::new()
    );
    let stale = "旧写法 `CallFailure::is_retryable` 与 `ResidentError::is_retryable`。\n";
    let failures = found("docs/reference/SPEC.md", stale);
    assert_eq!(
        names(&failures),
        ["CallFailure::is_retryable", "ResidentError::is_retryable"]
    );
}

#[test]
fn plugin_context_state_is_retired_while_handler_state_stays() {
    let live = "`AppCtx::state::<T>()` 与 `PluginRun::require_state::<T>()`。\n";
    assert_eq!(
        found("crates/core/docs/PLUGIN.md", live),
        Vec::<String>::new()
    );
    let stale = "在 `PluginRun::state::<T>()` 里读取。\n";
    assert_eq!(
        names(&found("crates/core/docs/PLUGIN.md", stale)),
        ["PluginRun::state"]
    );
}

#[test]
fn the_renamed_config_rule_is_caught_without_the_app_prefix() {
    let live = "`config_rule(\\|config\\| ..)` 与 `uses_config::<S>()`；`provide_with` 与 `config_rule` 的闭包；`#[derive(ConfigSection)]` 的 `check` 函数。\n";
    assert_eq!(found("docs/reference/SPEC.md", live), Vec::<String>::new());
    let stale = "| `check(\\|config\\| ..)` | 判定 |\n`provide_with` 与 `check` 的闭包。\n`provide_with`、`check`、`cron`\n";
    assert_eq!(found("docs/reference/SPEC.md", stale).len(), 3);
    let rustdoc = "/// 例如 `app.check(|config| Ok(()))`。\n";
    assert_eq!(found("src/app.rs", rustdoc).len(), 1);
}

#[test]
fn with_token_listed_as_a_test_app_method_is_caught_but_the_client_form_is_not() {
    let renamed: Vec<(&str, &str)> = renames()
        .map(|(name, current, _)| (*name, *current))
        .collect();
    let check_all = |source: &str| {
        check(
            &renamed,
            &[("docs/reference/SPEC.md".to_owned(), source.to_owned())],
        )
        .unwrap()
    };
    let live = "`app.client().with_token(token)` 带 bearer；`client()`、`acting_as(principal).await`、`session_client()` 返回 `TestClient`。\n";
    assert_eq!(check_all(live), Vec::<String>::new());
    let stale = [
        "| `acting_as_on(guard, principal).await`、`with_token(token)`、`session_client()` | 返回 |\n",
        "| `acting_as_on(guard, principal).await`, `with_token(token)`, `session_client()` | Return |\n",
        "- `with_token(token)`：带给定 bearer。\n",
        "由 `acting_as`、`with_token` 或 `session_client` 构造\n",
    ];
    for line in stale {
        assert_eq!(check_all(line).len(), 1, "{line}");
    }
}

#[test]
fn the_fly_member_facts_rename_does_not_block_the_fabric_type() {
    let renamed: Vec<(&str, &str)> = renames()
        .map(|(name, current, _)| (*name, *current))
        .collect();
    let check_all = |path: &str, source: &str| {
        check(&renamed, &[(path.to_owned(), source.to_owned())]).unwrap()
    };
    let fabric = "/// `MemberFacts` 与 `placement::MemberFacts`\n";
    assert_eq!(
        check_all("crates/fabric/src/placement/mod.rs", fabric),
        Vec::<String>::new()
    );
    let stale = "`kxed_livecell_fly::account::MemberFacts`\n";
    assert_eq!(
        names(&check_all("plugins/livecell/fly/docs/FLY.md", stale)),
        ["account::MemberFacts"]
    );
}

#[test]
fn rustdoc_lines_keep_their_line_numbers_and_code_is_ignored() {
    let source = "use a::AxumRouter;\n\n  /// 见 [`AxumRouter`]。\n//! 见 TaskOptions。\n";
    let failures = found("src/router.rs", &comments_and_strings(source));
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
        "tools/xtask/src/docs_check/renames/removed.rs",
        "fuzz/src/lib.rs",
        "docs/reference/SPEC.md",
    ] {
        assert!(!is_production_rust(path), "{path}");
    }
}

#[test]
fn line_comments_and_string_literals_of_production_rust_are_scanned() {
    let source = "let router = AxumRouter::new(); // 旧的 TaskOptions\nlet path = \"kxed.toml\";\nlet quote = '\"'; let raw = r#\"submit_at \"x\"\"#;\nlet text = \"跨行\n  emit_durable_in\";\n/* AxumRouter\n   EmitDurable */ let lifetime: &'static str = \"\";\n#[cfg(test)]\nmod tests {\n    // TaskOptions\n}\n";
    let failures = found("crates/x/src/lib.rs", &comments_and_strings(source));
    let lines: Vec<&str> = failures
        .iter()
        .map(|failure| failure.split(": mentions").next().unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            "crates/x/src/lib.rs:1",
            "crates/x/src/lib.rs:2",
            "crates/x/src/lib.rs:3",
            "crates/x/src/lib.rs:5",
            "crates/x/src/lib.rs:6",
            "crates/x/src/lib.rs:7",
        ]
    );
    assert_eq!(
        names(&failures),
        [
            "TaskOptions",
            "kxed.toml",
            "submit_at",
            "emit_durable_in",
            "AxumRouter",
            "EmitDurable"
        ]
    );
}

#[test]
fn a_comment_in_the_browser_runtime_is_scanned() {
    let source =
        "export function bind(root: Element): void {\n  // 与 EventContext 的字段一一对应\n}\n";
    let renamed: Vec<(&str, &str)> = renames()
        .map(|(name, current, _)| (*name, *current))
        .collect();
    let document = (
        "plugins/livecell/engine/browser/events.ts".to_owned(),
        source.to_owned(),
    );
    let failures = check(&renamed, &[document]).unwrap();
    assert_eq!(names(&failures), ["EventContext"]);
    assert!(failures[0].starts_with("plugins/livecell/engine/browser/events.ts:2:"));
}

#[test]
fn only_the_legacy_schema_check_may_spell_old_column_names_as_whole_literals() {
    let source = "const OLD: (&str, &str) = (\"due_unix_millis\", \"due_unix_ms\");\n// 旧列 due_unix_millis\nlet message = \"column dead_unix_millis\";\n";
    let renamed: Vec<(&str, &str)> = renames()
        .map(|(name, current, _)| (*name, *current))
        .collect();
    let legacy = "crates/runtime/src/task/storage/sql/schema/catalog.rs";
    let prose = legacy_prose(legacy, source).unwrap();
    let failures = check(&renamed, &[(legacy.to_owned(), prose)]).unwrap();
    assert_eq!(names(&failures), ["due_unix_millis", "dead_unix_millis"]);
    assert!(failures[0].starts_with(&format!("{legacy}:2:")));

    let other = "crates/runtime/src/task/storage/sql/control/schema.rs";
    assert!(legacy_prose(other, source).is_none());
    let failures = check(
        &renamed,
        &[(other.to_owned(), comments_and_strings(source))],
    )
    .unwrap();
    assert_eq!(
        names(&failures),
        ["due_unix_millis", "due_unix_millis", "dead_unix_millis"]
    );
}

#[test]
fn scripts_dashboards_and_native_configs_are_scanned_but_history_and_build_outputs_are_not() {
    for path in [
        "deploy/compose/smoke.sh",
        "plugins/livecell/engine/browser/index.ts",
        "plugins/livecell/engine/e2e/support.mjs",
        "deploy/observability/grafana-kxed.json",
        "examples/hello/config/default.toml",
        "deploy/observability/prometheus-rules.yaml",
        ".claude/rules/code-shape.md",
        "CLAUDE.md",
        "docs/reference/SPEC.md",
        "crates/core/src/lib.rs",
    ] {
        assert!(is_scanned(path), "{path}");
    }
    for path in [
        "CHANGELOG.md",
        "plugins/livecell/engine/assets/runtime.js.map",
        "plugins/livecell/engine/assets/vendor/alpine.json",
        "plugins/livecell/engine/pnpm-lock.yaml",
        "third_party/fred/Cargo.toml",
        "tools/xtask/src/docs_check/renames/framework.rs",
        ".claude/worktrees/check/CLAUDE.md",
    ] {
        assert!(!is_scanned(path), "{path}");
    }
}

#[test]
fn a_current_form_that_is_itself_renamed_is_reported() {
    let entries = [
        ("outbound_busy", "http_client_busy"),
        ("http_client_busy", "http_client_capacity_exceeded"),
        ("Metrics::evicted_total", "Metrics::evictions"),
        ("old_getter", "Metrics::evicted_total"),
        ("stale_method", "Store::stale_record"),
        ("stale_record", "database_version_conflict"),
        ("submit_at", "ctx.submit(task).at(..)"),
    ];
    let failures = chained(&entries);
    let names: Vec<&str> = failures
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap())
        .collect();
    assert_eq!(names, ["outbound_busy", "old_getter", "stale_method"]);
    assert!(failures[0].contains("lists `http_client_busy` as its current form"));
}

#[test]
fn task_schema_mismatch_expected_version_does_not_block_procedure_optimistic_lock() {
    let live =
        "MCP `execute_tools` 与 `procedure::expected_version()` 透传乐观锁 `expected_version`。\n";
    assert_eq!(
        found("docs/reference/PROCEDURE.md", live),
        Vec::<String>::new()
    );
    let stale = "旧字段 `SchemaMismatch.expected_version` 已改名。\n";
    assert_eq!(
        names(&found("crates/runtime/docs/TASK.md", stale)),
        ["SchemaMismatch.expected_version"]
    );
}

#[test]
fn the_rename_tables_have_no_chained_entries() {
    let entries: Vec<(&str, &str)> = REMOVED
        .iter()
        .copied()
        .chain(renames().map(|(name, current, _)| (*name, *current)))
        .chain(INTERNAL.iter().copied())
        .collect();
    assert_eq!(chained(&entries), Vec::<String>::new());
}
