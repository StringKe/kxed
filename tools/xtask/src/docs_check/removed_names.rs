//! 删除或改名的公开 API 散在教程、合同、README、告警说明与 rustdoc 里，手工清零总会漏；按名单扫描现行
//! Markdown、告警规则与生产 `.rs` 的 `///`、`//!` 行，历史记录（CHANGELOG、UPGRADING、verification）照旧保留原文。

use super::patch_retirement::HISTORY;
use super::{read, Tracked};
use anyhow::Result;
use std::path::Path;

const ALERT_RULES: &str = "deploy/observability/";

/// 已删除的名字与现行写法；名字两端是标识符字符时按整词匹配，`TaskOptionsError` 不算提到 `TaskOptions`。
pub(super) const REMOVED: &[(&str, &str)] = &[
    ("submit_at", "ctx.submit(task).at(..)"),
    ("submit_after", "ctx.submit(task).after(..)"),
    ("submit_in", "ctx.submit(task).within(&txn)"),
    ("TaskOptions", "the Submit builder methods"),
    ("with_affinity", "Submit::affinity"),
    ("with_idempotency_key", "Submit::key"),
    ("with_retryable_failures", "RetryPolicy::idempotent()"),
    ("RetryableFailure", "FailureClass"),
    ("retry_class", "CallFailure::class()"),
    ("recorded_class", "CallFailure::class()"),
    ("should_retry", "the error type's CallFailure::class()"),
    ("CallFailure::is_retryable", "FailureClass::can_retry"),
    ("Reject::is_retryable", "FailureClass::can_retry"),
    (
        "NormalTask::is_retryable",
        "the error type's CallFailure::class()",
    ),
    (
        "ResidentCallError::is_retryable",
        "CallFailure::class().can_retry(false)",
    ),
    (
        "ResidentError::is_retryable",
        "CallFailure::class().can_retry(false)",
    ),
    ("emit_durable_in", "ctx.emit_durable(event).within(&txn)"),
    ("emit_durable_with_key", "ctx.emit_durable(event).key(..)"),
    ("durable_delivery_key", "TaskCtx::delivery_key()"),
    ("event_version_mismatch", "kxed_event_decode_reject_total"),
    ("#[on(E, once", "#[on(E)]"),
    ("per-process #[on", "#[on(E, every_process)]"),
    ("once subscriber", "the default #[on(E)] subscriber"),
    ("postcard body", "CBOR body"),
    ("exit_on_config_error", "App::provide_with"),
    ("config_check_requested", "App::provide_with"),
    ("CONFIG_CHECK_VARIABLE", "App::provide_with"),
    ("run_blocking", "#[kxed::main] with run().await"),
    ("runtime_config", "App::config(ConfigLoader)"),
    ("kxed.toml", "config/**/*.toml"),
    ("config/<env>.toml", "config/environments/<env>/"),
    ("kxed::task_storage", "kxed::task::storage"),
    ("AxumRouter", "kxed::axum::Router"),
    ("HandlesRegistered", "HandlesAttribute"),
    ("DbResultExt", "`?` on sea_orm::DbErr"),
    ("ResourceFuture", "async fn"),
    ("CallRetry::idempotent()", "CallRetry::new(n).idempotent()"),
    ("PluginBuild::state", "PluginBuild::require_state"),
    ("PluginRun::state", "PluginRun::require_state"),
    ("PluginStop::state", "PluginStop::require_state"),
    ("ConfigRepository::section", "ConfigRepository::config"),
    (".section::<", ".config::<"),
    (
        "identity version",
        "the declaration name; payloads are matched by field name",
    ),
    ("identity and version", "the declaration name"),
    (
        "return NoRoute instead of being decoded",
        "frames are still exchanged; the shape table is diagnostic only",
    ),
    (
        "PartiallyDelivered",
        "Ok(()) with kxed_topic_partial_busy_total",
    ),
    (
        "broadcast_partially_delivered",
        "Ok(()) with kxed_topic_partial_busy_total",
    ),
    ("PanelFuture", "async fn in PanelAccess"),
    ("App::check", "App::config_rule or App::uses_config"),
    ("duplicate HTTP route", "conflicting HTTP route"),
];

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let alerts = tracked
        .files()
        .filter(|path| path.starts_with(ALERT_RULES) && path.ends_with(".yaml"));
    let mut documents = tracked
        .markdown()
        .filter(|document| !HISTORY.iter().any(|history| document.starts_with(history)))
        .chain(alerts)
        .map(|document| Ok((document.to_owned(), read(root, document)?)))
        .collect::<Result<Vec<_>>>()?;
    for path in tracked.files().filter(|path| is_production_rust(path)) {
        documents.push((path.to_owned(), doc_lines(&read(root, path)?)));
    }
    Ok(check(REMOVED, &documents))
}

/// xtask 的 rustdoc 要描述名单本身，测试要构造旧写法，都不是面向应用的 API 文档。
pub(super) fn is_production_rust(path: &str) -> bool {
    const SKIPPED: &[&str] = &["third_party/", "tools/xtask/", "fuzz/"];
    let name = path.rsplit('/').next().unwrap_or(path);
    path.ends_with(".rs")
        && !SKIPPED.iter().any(|prefix| path.starts_with(prefix))
        && !path.starts_with("tests/")
        && !path.contains("/tests/")
        && name != "tests.rs"
        && !name.ends_with("_tests.rs")
}

/// 只留 `///` 与 `//!` 行，其余行置空，报告里的行号仍是源文件行号。
pub(super) fn doc_lines(source: &str) -> String {
    source
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("///") || trimmed.starts_with("//!") {
                line
            } else {
                ""
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn check(removed: &[(&str, &str)], documents: &[(String, String)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (document, source) in documents {
        for (index, line) in source.lines().enumerate() {
            for (name, current) in removed {
                if mentions(line, name) {
                    failures.push(format!(
                        "{document}:{}: mentions the removed API `{name}`; write `{current}`",
                        index + 1
                    ));
                }
            }
        }
    }
    failures
}

fn mentions(line: &str, name: &str) -> bool {
    let bounded_start = is_word(name.chars().next());
    let bounded_end = is_word(name.chars().next_back());
    line.match_indices(name).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + name.len()..].chars().next();
        !(bounded_start && is_word(before)) && !(bounded_end && is_word(after))
    })
}

fn is_word(character: Option<char>) -> bool {
    character.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}
