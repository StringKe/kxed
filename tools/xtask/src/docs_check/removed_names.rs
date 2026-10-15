//! 删除或改名的公开 API 散在教程、合同、README、告警说明与 rustdoc 里，手工清零总会漏；按名单扫描现行
//! Markdown、告警规则与生产 `.rs` 的 `///`、`//!` 行。历史记录（CHANGELOG、UPGRADING、verification）照旧保留原文，
//! UPGRADING「改后」的代码块会被读者照抄，按现行写法检查，散文提到旧名字时要链接现行小节（`upgrading_links`）。

use super::patch_retirement::HISTORY;
use super::{markdown, read, upgrading_links, Tracked};
use anyhow::Result;
use std::path::Path;

const ALERT_RULES: &str = "deploy/observability/";
const UPGRADING: &str = "docs/UPGRADING.md";
const AFTER: &str = "改后";

/// 已删除的名字与现行写法；名字两端是标识符字符时按整词匹配，`TaskOptionsError` 不算提到 `TaskOptions`。
#[rustfmt::skip]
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
    ("NormalTask::is_retryable", "the error type's CallFailure::class()"),
    ("ResidentCallError::is_retryable", "CallFailure::class().can_retry(false)"),
    ("ResidentError::is_retryable", "CallFailure::class().can_retry(false)"),
    ("emit_durable_in", "ctx.emit(event).within(&txn)"),
    ("emit_durable_with_key", "ctx.emit(event).key(..)"),
    ("emit_durable", "ctx.emit(event)"),
    ("AppCtxDurableEvents", "AppCtxEvents"),
    ("EmitDurableError", "EmitError"),
    ("EmitDurable", "Emit"),
    ("durable_delivery_key", "TaskCtx::delivery_key()"),
    ("kxed::event::EventService", "ctx.emit(event).await, or kxed_event::EventService from a direct kxed-event dependency"),
    ("event_version_mismatch", "kxed_event_decode_reject_total"),
    ("#[on(E, once", "#[on(E)]"),
    ("per-process #[on", "#[on(E, every_process)]"),
    ("once subscriber", "the default #[on(E)] subscriber"),
    ("postcard body", "CBOR body"),
    ("exit_on_config_error", "App::provide_with"),
    ("config_check_requested", "App::provide_with"),
    ("CONFIG_CHECK_VARIABLE", "App::provide_with"),
    ("KXED_CONFIG_CHECK", "./app config check"),
    ("run_command", "#[derive(Command)]"),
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
    ("identity version", "the declaration name; payloads are matched by field name"),
    ("identity and version", "the declaration name"),
    ("return NoRoute instead of being decoded", "frames are still exchanged; the shape table is diagnostic only"),
    ("PartiallyDelivered", "Ok(()) with kxed_topic_partial_busy_total"),
    ("broadcast_partially_delivered", "Ok(()) with kxed_topic_partial_busy_total"),
    ("PanelFuture", "async fn in PanelAccess"),
    ("AccessFuture", "async fn in GuardAccess"),
    ("AuthFuture", "async fn in AuthStore and AuthSessionValidator"),
    ("RecordFuture", "async fn in RecordSource"),
    ("DetailFuture", "async fn in RecordSource"),
    ("TreeFuture", "async fn in TreeLoader"),
    ("SearchFuture", "async fn in GlobalSearchSource"),
    ("NavigationBatchFuture", "async fn in NavigationAccess"),
    ("AccountFuture", "async fn in AccountService"),
    ("AdminFuture", "async fn in AccountAdmin"),
    ("&dyn AccountAdmin", "AccountAdminRef::new(self)"),
    ("command::erased_run", "kxed_core::command::erased_entry"),
    ("Router::layer wraps the routes", "Router::layer wraps every route in its scope, wherever it is written"),
    ("NavigationDecisionFuture", "async fn in NavigationAuthorizer"),
    ("NavigationVisibility", "a closure passed to visible_for"),
    ("NavigationAccessFuture", "a closure passed to visible_for"),
    ("UploadFuture", "a closure passed to UploadHandler::new"),
    ("UploadDiscardFuture", "a closure passed to on_discard"),
    ("kxed_plugin_session::async_trait", "async fn in SessionBackend"),
    ("kxed::plugins::session::async_trait", "async fn in SessionBackend"),
    ("require_identity()?", "require_identity().await?"),
    ("require_identity_for(guard)?", "require_identity_for(guard).await?"),
    ("TaskSpec::IDENTITY", "TaskSpec::NAME"),
    ("App::check", "App::config_rule or App::uses_config"),
    ("`check(\\|config", "`config_rule(\\|config\\| ..)`"),
    ("`check(|config", "`config_rule(|config| ..)`"),
    (".check(|config", ".config_rule(|config| ..)"),
    ("与 `check` 的闭包", "与 `config_rule` 的闭包"),
    ("`provide_with`、`check`", "`provide_with`、`config_rule`、`uses_config`"),
    ("duplicate HTTP route", "conflicting HTTP route"),
    ("DeadLetter.version", "DeadLetter.name"),
    ("TaskBacklog.version", "TaskBacklog.name"),
    ("`name` 与 `version`", "the declaration `name`"),
    ("rejected by every member", "rejected by every target"),
    ("expected_version", "TaskLookupError::SchemaMismatch.expected_name"),
    ("actual_version", "TaskLookupError::SchemaMismatch.actual_name"),
    ("requeue_all_dead", "TaskService::requeue_dead_letters"),
    ("DeclaredIdentity", "DeclaredName"),
    ("IdentityKind", "NameKind"),
    ("ConfigReport::identities", "ConfigReport::names"),
    ("`identity:` 段", "`name:` 段"),
    ("kxed_task_unregistered_identity_records", "kxed_task_unregistered_name_records"),
    ("KxedTaskUnregisteredIdentityRecords", "KxedTaskUnregisteredNameRecords"),
    ("SeaOrmAccountService::migrate", "SeaOrmAccountService::migrations()"),
    ("identity_census", "TaskStore::name_census"),
    ("IdentityCount", "NameCount"),
    ("DuplicateIdentity", "DuplicateName"),
    ("InvalidIdentity", "InvalidName"),
    ("get_by_identity", "Tasks::get_by_name"),
    ("expected_identity", "TaskLookupError::SchemaMismatch.expected_name"),
    ("actual_identity", "TaskLookupError::SchemaMismatch.actual_name"),
    ("ResidentIdentity", "DeclaredResident"),
    ("SessionPlugin::with_backend", "SessionPlugin::backend"),
    ("kxed_event_drop_total{identity", "kxed_event_drop_total{name}"),
    ("kxed_event_durable_skipped_total{identity", "kxed_event_durable_skipped_total{name}"),
    ("kxed_event_handler_total{identity", "kxed_event_handler_total{name}"),
    ("kxed_event_handler_seconds_total{identity", "kxed_event_handler_seconds_total{name}"),
    ("kxed_event_handler_inflight{identity", "kxed_event_handler_inflight{name}"),
    ("SessionPlugin::database()", "SessionPlugin::new() with session.backend = database"),
    ("session-sqlite", "session plus seaorm-sqlite"),
    ("session-postgres", "session plus seaorm-postgres"),
    ("session-mysql", "session plus seaorm-mysql"),
    ("SessionBackendKind::Auto", "SessionBackendKind::Memory"),
    ("CacheBackendKind::Auto", "CacheBackendKind::Memory"),
    ("RateLimitBackendKind::Auto", "RateLimitBackendKind::Memory"),
    ("backend = \"auto\"", "backend = \"redis\""),
    ("LivecellPlugin::with_config", "LivecellPlugin::limits"),
    ("ObjectStorePlugin::with_stores", "ObjectStorePlugin::stores"),
    ("LivecellAppCtx::require", "LivecellAppCtx::call"),
    ("LivecellAppCtx::get", "LivecellAppCtx::call"),
    ("FlyAccounts::admin", "FlyAccounts::require_admin"),
    ("account_error_of", "FlyAdmin"),
    ("KXED__FLY_TENANT__TOTP_KEY", "KXED__FLY__ACCOUNTS__TOTP_KEY"),
    ("undeclared_listed", "CronSchedulePage { rows, next }"),
    ("covers_undeclared", "CronStore::cron_catalog -> Vec<StoredCronSchedule>"),
    ("CronCatalogPage", "Vec<StoredCronSchedule>"),
    ("only_declared", "CronCatalog { tasks, after, limit }"),
    ("plugins::openapi::RouteDocs", "Router::api"),
    ("auth prune --limit", "auth prune, repeated while `more` is true"),
    ("token has no abilities", "LoginOptions::default() carries abilities [\"*\"]"),
    ("TestApp::submitted", "TestApp::submissions"),
    (".submitted::<", ".submissions::<"),
    ("HttpRequest::json::<", "HttpRequest::receive_json::<T>()"),
    ("HttpRequest::text", "HttpRequest::receive_text"),
    ("AuthorizationService::authorize", "AuthorizationService::authorize_path"),
    ("AuthorizationService::allows", "AuthorizationService::allows_path"),
    ("database_not_found", "not_found"),
    ("kxed::task::Maintenance", "kxed::maintenance::Maintenance"),
    ("MaintenanceTooLarge", "MaintenanceError::MessageTooLarge"),
    ("signature_header", "const SCHEME in impl WebhookSource"),
    ("timestamp_header", "const SCHEME in impl WebhookSource"),
    ("Webhook-Signature", "Kxed-Signature"),
    ("Webhook-Timestamp", "Kxed-Timestamp"),
    ("presence_joined", "presence_diff"),
    ("presence_left", "presence_diff"),
    ("KXED_SESSION_KEY_BASE64", "KXED_APP_KEY"),
    ("TrustedProxyMode", "security.trusted_proxy.policy"),
    ("livecell.forward.trusted_proxy", "security.trusted_proxy.policy"),
    ("fly.accounts.trusted_proxy", "security.trusted_proxy.policy"),
    ("TestApp::tasks()", "app.tasks()?"),
    ("TestRequest::bearer_auth", "TestRequest::with_token"),
    ("HttpRequest::bearer", "HttpRequest::with_token"),
    ("HttpRequest::basic_auth", "HttpRequest::with_basic_auth"),
    ("body_json", "json"),
    ("body_form", "form"),
    ("first_delivery", "Cache::once"),
    ("into_principal", "PendingLogin::verify, which returns the AuthPrincipal"),
    (".unique(key, UniquePolicy", ".unique(key) or .unique_until_started(key)"),
    ("webhooks.<name>.scheme", "const SCHEME in impl WebhookSource"),
    ("KXED__WEBHOOKS__<NAME>__SCHEME", "const SCHEME in impl WebhookSource"),
    ("scheme = \"kxed\"", "const SCHEME in impl WebhookSource"),
    ("scheme = \"stripe\"", "const SCHEME: WebhookScheme = WebhookScheme::Stripe"),
    ("scheme = \"github\"", "const SCHEME: WebhookScheme = WebhookScheme::Github"),
    ("scheme = \"standard_webhooks\"", "const SCHEME: WebhookScheme = WebhookScheme::StandardWebhooks"),
    ("webhook_scheme_mismatch", "App::webhook::<S>() checked by config check"),
    (".exclusive(key, ExclusiveMode", ".exclusive(key) or .exclusive_or_skip(key)"),
    ("exclusive_queued", "exclusive_or_queue"),
    ("AccountLogin::TwoFactor", "AccountLogin::Challenge"),
    ("SeaOrmAccounts::new", "AuthPlugin::with_accounts() and ctx.accounts()"),
    ("require_state::<SeaOrmAccounts>", "ctx.accounts()"),
    ("verify_or_placeholder", "PasswordVerifier::verify_and_upgrade"),
    ("ObjectStores::with_read_buffer_bytes", "ObjectStorePlugin::read_buffer_bytes"),
    ("FlySecondFactors::delete_user_within", "FlyAdmin::delete_user_within"),
    ("deny_private_targets", "http_client.only_public_targets"),
    ("ctx.totp_setup()?", "ctx.accounts()?.totp_setup() or ctx.totp_setup(accounts)?"),
    ("AutoComplete", "Autocomplete"),
    ("AutoCompleteOption", "AutocompleteOption"),
    ("sdui::widget::", "sdui::widgets::"),
    ("kxed_livecell_sdui::widget::", "kxed_livecell_sdui::widgets::"),
    ("bin/kxed-full-backend", "bin/kxed-example-full-backend"),
    ("release/kxed-full-backend", "release/kxed-example-full-backend"),
    ("debug/kxed-full-backend", "debug/kxed-example-full-backend"),
    ("debug/kxed-fly-tenant", "debug/kxed-example-fly-tenant"),
    ("app.kubernetes.io/name: kxed-full-backend", "app.kubernetes.io/name: kxed-example-full-backend"),
    ("app.kubernetes.io/name=kxed-full-backend", "app.kubernetes.io/name=kxed-example-full-backend"),
    ("kxed-custom-tcp-framer", "kxed-example-custom-tcp-framer"),
    ("kxed-grpc", "kxed-example-grpc"),
    ("kxed-http-features", "kxed-example-http-features"),
    ("kxed-plugin-lifecycle", "kxed-example-plugin-lifecycle"),
    ("kxed-result-dispatch", "kxed-example-result-dispatch"),
    ("kxed-task-queues", "kxed-example-task-queues"),
    ("kxed-mailer token", "kxed-example-mailer token"),
    ("kxed-node", "kxed-fabric-node"),
    ("`kxed-orchestrator`", "`kxed-fabric-orchestrator`"),
    ("release/kxed-orchestrator", "release/kxed-fabric-orchestrator"),
    ("kxed-browser", "kxed-livecell-browser"),
    ("KXED_NODE_BIN", "KXED_FABRIC_NODE_BIN"),
    ("k8s-runtime-prepare", "cargo xtask kustomize-prepare"),
    ("yaml-parse", "cargo xtask kustomize-parse"),
    ("db-outage postgres", "db-outage pg"),
    ("renamed-event-consumer", "kxed-renamed-event"),
    ("renamed-resident-consumer", "kxed-renamed-resident"),
    ("renamed-task-consumer", "kxed-renamed-task"),
    ("-p renamed-facade-consumer", "-p kxed-renamed-facade"),
    ("as_actor", "within_actor"), ("with_current_actor", "within_current_actor"),
    ("identity_unavailable", "is_identity_unavailable"), ("identity_unavailable_for", "is_identity_unavailable_for"), ("primary_unavailable", "is_primary_unavailable"), ("HealthGate::degraded", "HealthGate::is_degraded"),
    ("conn_id", "Ws::connection_id"), ("with_conn_id", "Ws::with_connection_id"), ("Udp::src", "Udp::peer_addr"), ("local_topic_member_count", "topic_member_count_local"),
    ("ErrorSource", "ErrorOrigin"), ("EnvironmentSource", "EnvironmentOrigin"),
    ("kxed_event::AppCtxEvents", "kxed_event::AppCtxFanout::emit_fanout"), ("payload_bytes_within", "payload_bytes_capped"),
    ("DispatchFut", "DispatchFuture"), ("OnFut", "OnFuture"), ("DispatchReg", "DispatchRegistration"), ("EventCodecReg", "EventCodecRegistration"),
    ("fabric.cluster_id", "fabric.cluster.id"), ("KXED__FABRIC__CLUSTER_ID", "KXED__FABRIC__CLUSTER__ID"), ("retire_deadline", "fabric.session.retire_timeout"), ("KXED__FABRIC__SESSION__RETIRE_DEADLINE", "KXED__FABRIC__SESSION__RETIRE_TIMEOUT"),
    ("FabricConfig::", "FabricSettings::"), ("FabricSection", "FabricConfig"), ("CLUSTER_SEEDS", "SEEDS"), ("FABRIC_PSK_ACCEPT", "PSK_ACCEPT"),
    ("CodecErr", "CodecError"), ("AskErr", "AskError"), ("AckErr", "AckError"), ("TopicId::as_str", "TopicId::as_bytes"),
    ("TelemetrySection", "TelemetryConfig"), ("HealthChecksSection", "HealthChecksConfig"), ("ServerSection", "ServerConfig"), ("ResidentsSection", "ResidentsConfig"),
    ("DispatchSection", "DispatchConfig"), ("TasksSection", "TasksConfig"), ("StaticFilesSection", "StaticFilesConfig"), ("ConfigPolicySection", "ConfigPolicyConfig"),
    ("state_missing", "state_not_registered"), ("event_durable_handler_missing", "event_durable_handler_not_registered"), ("database_error", "database_failed"), ("topic_limit", "topic_limit_exceeded"),
    ("dispatch_encode", "dispatch_encode_failed"), ("dispatch_decode", "dispatch_decode_failed"), ("dispatch_reply_encode", "dispatch_reply_encode_failed"),
    ("http_request", "the http.request span"),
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
    let mut failures = Vec::new();
    if tracked.is_file(UPGRADING) {
        let source = read(root, UPGRADING)?;
        documents.push((UPGRADING.to_owned(), after_blocks(&source)));
        failures.extend(upgrading_links::check(
            &source,
            REMOVED,
            upgrading_links::CURRENT_SECTIONS,
        ));
    }
    failures.extend(check(REMOVED, &documents));
    Ok(failures)
}

/// 只留上一个非空行以「改后」开头的代码块正文，其余行置空，报告里的行号仍是源文件行号。
pub(super) fn after_blocks(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut kept = vec![""; lines.len()];
    for fence in markdown::outline(source).fences {
        let opening = fence.line.saturating_sub(1).min(lines.len());
        let label = lines[..opening]
            .iter()
            .rev()
            .map(|line| line.trim())
            .find(|line| !line.is_empty())
            .unwrap_or_default();
        if !label.starts_with(AFTER) {
            continue;
        }
        let start = (opening + 1).min(lines.len());
        let end = (start + fence.body.lines().count()).min(lines.len());
        kept[start..end].copy_from_slice(&lines[start..end]);
    }
    kept.join("\n")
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

pub(super) fn mentions(line: &str, name: &str) -> bool {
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
