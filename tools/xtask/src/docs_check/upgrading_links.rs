//! UPGRADING 按时间追加，旧小节的散文与表格会照当时的写法提到后来删掉的名字；读者从旧 rev 逐节迁移时，
//! 要能从这样的小节直接跳到给出现行写法的小节，否则会按过期写法改一遍再改回来。

use super::removed_names::mentions;
use super::upgrading::UPGRADING;
use std::collections::{BTreeSet, HashSet};

/// 已删名字到给出它现行写法的 UPGRADING 小节；UPGRADING 散文提到的已删名字必须在这里登记。
#[rustfmt::skip]
pub(super) const CURRENT_SECTIONS: &[(&str, &str)] = &[
    ("submit_at", "task-submit"),
    ("submit_after", "task-submit"),
    ("submit_in", "task-submit"),
    ("TaskOptions", "task-submit"),
    ("with_affinity", "task-submit"),
    ("with_idempotency_key", "task-submit"),
    ("with_retryable_failures", "failure-classes"),
    ("RetryableFailure", "failure-classes"),
    ("retry_class", "failure-classes"),
    ("recorded_class", "failure-classes"),
    ("should_retry", "failure-classes"),
    ("CallFailure::is_retryable", "failure-classes"),
    ("Reject::is_retryable", "failure-classes"),
    ("NormalTask::is_retryable", "failure-classes"),
    (
        "ResidentCallError::is_retryable",
        "resident-error-inherent-methods",
    ),
    (
        "ResidentError::is_retryable",
        "resident-error-inherent-methods",
    ),
    ("CallRetry::idempotent()", "failure-classes"),
    ("emit_durable_in", "events"),
    ("emit_durable_with_key", "events"),
    ("emit_durable", "events"),
    ("AppCtxDurableEvents", "events"),
    ("EmitDurableError", "events"),
    ("EmitDurable", "events"),
    ("durable_delivery_key", "events"),
    ("kxed::event::EventService", "events"),
    ("event_version_mismatch", "payload-codec"),
    ("#[on(E, once", "event-on-default"),
    ("per-process #[on", "event-on-default"),
    ("once subscriber", "event-on-default"),
    ("postcard body", "payload-codec"),
    ("exit_on_config_error", "app-entry"),
    ("config_check_requested", "app-entry"),
    ("CONFIG_CHECK_VARIABLE", "app-entry"),
    ("KXED_CONFIG_CHECK", "commands"),
    ("run_command", "commands"),
    ("run_blocking", "app-entry"),
    ("runtime_config", "app-entry"),
    ("kxed::task_storage", "facade-paths"),
    ("AxumRouter", "facade-paths"),
    ("HandlesRegistered", "facade-paths"),
    ("DbResultExt", "database-errors"),
    ("ResourceFuture", "fly-resource-async"),
    ("ConfigRepository::section", "config-repository-config"),
    (".section::<", "config-repository-config"),
    ("PartiallyDelivered", "broadcast-error"),
    ("broadcast_partially_delivered", "broadcast-error"),
    ("PanelFuture", "panel-access-async"),
    ("AccessFuture", "guard-access-async"),
    ("AuthFuture", "auth-store-async"),
    ("RecordFuture", "async-app-traits"),
    ("DetailFuture", "async-app-traits"),
    ("TreeFuture", "async-app-traits"),
    ("SearchFuture", "async-app-traits"),
    ("NavigationBatchFuture", "async-app-traits"),
    ("AccountFuture", "async-app-traits"),
    ("AdminFuture", "account-admin-async"),
    ("&dyn AccountAdmin", "account-admin-async"),
    ("command::erased_run", "command-check"),
    ("Router::layer wraps the routes", "router-layer"),
    ("NavigationDecisionFuture", "livecell-navigation-async"),
    ("NavigationVisibility", "livecell-navigation-async"),
    ("NavigationAccessFuture", "livecell-navigation-async"),
    ("UploadFuture", "livecell-navigation-async"),
    ("UploadDiscardFuture", "livecell-navigation-async"),
    ("kxed_plugin_session::async_trait", "session-backend-async"),
    (
        "kxed::plugins::session::async_trait",
        "session-backend-async",
    ),
    ("require_identity()?", "require-identity-async"),
    ("require_identity_for(guard)?", "require-identity-async"),
    ("TaskSpec::IDENTITY", "task-spec-name"),
    ("App::check", "uses-config"),
    ("`check(\\|config", "uses-config"),
    ("`check(|config", "uses-config"),
    (".check(|config", "uses-config"),
    ("与 `check` 的闭包", "uses-config"),
    ("`provide_with`、`check`", "uses-config"),
    ("duplicate HTTP route", "http-route-conflict"),
    ("expected_version", "task-name-fields"),
    ("actual_version", "task-name-fields"),
    ("DeadLetter.version", "task-name-fields"),
    ("TaskBacklog.version", "task-name-fields"),
    ("`name` 与 `version`", "task-name-fields"),
    ("PluginBuild::state", "plugin-api"),
    ("PluginRun::state", "plugin-api"),
    ("PluginStop::state", "plugin-api"),
    ("identity version", "declaration-names"),
    ("identity and version", "declaration-names"),
    (
        "return NoRoute instead of being decoded",
        "declaration-names",
    ),
    ("rejected by every member", "broadcast-error"),
    ("kxed.toml", "config-format"),
    ("config/<env>.toml", "config-format"),
    ("requeue_all_dead", "dead-letter-replay"),
    ("DeclaredIdentity", "declared-names-report"),
    ("IdentityKind", "declared-names-report"),
    ("ConfigReport::identities", "declared-names-report"),
    ("`identity:` 段", "declared-names-report"),
    (
        "kxed_task_unregistered_identity_records",
        "declared-names-report",
    ),
    (
        "KxedTaskUnregisteredIdentityRecords",
        "declared-names-report",
    ),
    ("SeaOrmAccountService::migrate", "fly-account-database"),
    ("identity_census", "declared-names-report"),
    ("IdentityCount", "declared-names-report"),
    ("DuplicateIdentity", "declared-names-report"),
    ("InvalidIdentity", "declared-names-report"),
    ("get_by_identity", "declared-names-report"),
    ("expected_identity", "declared-names-report"),
    ("actual_identity", "declared-names-report"),
    ("ResidentIdentity", "declared-names-report"),
    ("SessionPlugin::with_backend", "session-backend-constructor"),
    ("kxed_event_drop_total{identity", "declared-names-report"),
    (
        "kxed_event_durable_skipped_total{identity",
        "declared-names-report",
    ),
    ("kxed_event_handler_total{identity", "declared-names-report"),
    (
        "kxed_event_handler_seconds_total{identity",
        "declared-names-report",
    ),
    (
        "kxed_event_handler_inflight{identity",
        "declared-names-report",
    ),
    ("SessionPlugin::database()", "session-database-one-way"),
    ("session-sqlite", "session-database-one-way"),
    ("session-postgres", "session-database-one-way"),
    ("session-mysql", "session-database-one-way"),
    ("SessionBackendKind::Auto", "backend-explicit"),
    ("CacheBackendKind::Auto", "backend-explicit"),
    ("RateLimitBackendKind::Auto", "backend-explicit"),
    ("backend = \"auto\"", "backend-explicit"),
    ("LivecellPlugin::with_config", "livecell-one-way"),
    ("ObjectStorePlugin::with_stores", "livecell-one-way"),
    ("LivecellAppCtx::require", "livecell-one-way"),
    ("LivecellAppCtx::get", "livecell-one-way"),
    ("FlyAccounts::admin", "fly-admin"),
    ("account_error_of", "livecell-one-way"),
    ("KXED__FLY_TENANT__TOTP_KEY", "fly-seaorm-entry"),
    ("undeclared_listed", "cron-catalog"),
    ("covers_undeclared", "cron-catalog"),
    ("CronCatalogPage", "cron-catalog"),
    ("only_declared", "cron-catalog"),
    ("plugins::openapi::RouteDocs", "openapi-route-docs"),
    ("auth prune --limit", "auth-prune-limit"),
    ("token has no abilities", "auth-token-default-abilities"),
    ("TestApp::submitted", "testing-submissions"),
    (".submitted::<", "testing-submissions"),
    ("HttpRequest::json::<", "outbound-receive-redirect"),
    ("HttpRequest::text", "outbound-receive-redirect"),
    ("AuthorizationService::authorize", "authz-path-methods"),
    ("AuthorizationService::allows", "authz-path-methods"),
    ("database_not_found", "app-err-not-found"),
    ("kxed::task::Maintenance", "maintenance-error"),
    ("MaintenanceTooLarge", "maintenance-error"),
    ("signature_header", "webhook-schemes"),
    ("timestamp_header", "webhook-schemes"),
    ("Webhook-Signature", "webhook-schemes"),
    ("Webhook-Timestamp", "webhook-schemes"),
    ("presence_joined", "presence-diff"),
    ("presence_left", "presence-diff"),
    ("KXED_SESSION_KEY_BASE64", "compose-app-key"),
    ("TrustedProxyMode", "client-ip-source"),
    ("livecell.forward.trusted_proxy", "client-ip-source"),
    ("fly.accounts.trusted_proxy", "client-ip-source"),
    ("TestApp::tasks()", "same-names"),
    ("TestRequest::bearer_auth", "same-names"),
    ("HttpRequest::bearer", "same-names"),
    ("HttpRequest::basic_auth", "same-names"),
    ("body_json", "same-names"),
    ("body_form", "same-names"),
    ("first_delivery", "webhook-once"),
    ("into_principal", "pending-login-verify"),
    (".unique(key, UniquePolicy", "task-unique-method"),
    ("webhooks.<name>.scheme", "webhook-scheme-registration"),
    ("KXED__WEBHOOKS__<NAME>__SCHEME", "webhook-scheme-registration"),
    ("scheme = \"kxed\"", "webhook-scheme-registration"),
    ("scheme = \"stripe\"", "webhook-scheme-registration"),
    ("scheme = \"github\"", "webhook-scheme-registration"),
    ("scheme = \"standard_webhooks\"", "webhook-scheme-registration"),
    ("webhook_scheme_mismatch", "webhook-scheme-registration"),
    (".exclusive(key, ExclusiveMode", "task-exclusive-method"),
    ("exclusive_queued", "task-submit-key-only"),
    ("AccountLogin::TwoFactor", "auth-accounts-handle"),
    ("SeaOrmAccounts::new", "auth-accounts-handle"),
    ("require_state::<SeaOrmAccounts>", "auth-accounts-handle"),
    ("verify_or_placeholder", "login-verify-and-upgrade"),
    ("ObjectStores::with_read_buffer_bytes", "object-store-read-buffer-builder"),
    ("FlySecondFactors::delete_user_within", "fly-admin-delete-within"),
    ("deny_private_targets", "outbound-public-targets"),
    ("ctx.totp_setup()?", "account-by-id"),
    ("AutoComplete", "sdui-module-names"),
    ("AutoCompleteOption", "sdui-module-names"),
    ("sdui::widget::", "sdui-module-names"),
    ("kxed_livecell_sdui::widget::", "sdui-module-names"),
    ("bin/kxed-full-backend", "example-binary-names"),
    ("release/kxed-full-backend", "example-binary-names"),
    ("debug/kxed-full-backend", "example-binary-names"),
    ("debug/kxed-fly-tenant", "example-binary-names"),
    ("app.kubernetes.io/name: kxed-full-backend", "example-binary-names"),
    ("app.kubernetes.io/name=kxed-full-backend", "example-binary-names"),
    ("kxed-custom-tcp-framer", "example-binary-names"),
    ("kxed-grpc", "example-binary-names"),
    ("kxed-http-features", "example-binary-names"),
    ("kxed-plugin-lifecycle", "example-binary-names"),
    ("kxed-result-dispatch", "example-binary-names"),
    ("kxed-task-queues", "example-binary-names"),
    ("kxed-mailer token", "example-binary-names"),
    ("kxed-node", "benchmark-and-xtask-names"),
    ("`kxed-orchestrator`", "benchmark-and-xtask-names"),
    ("release/kxed-orchestrator", "benchmark-and-xtask-names"),
    ("kxed-browser", "benchmark-and-xtask-names"),
    ("KXED_NODE_BIN", "benchmark-and-xtask-names"),
    ("k8s-runtime-prepare", "benchmark-and-xtask-names"),
    ("yaml-parse", "benchmark-and-xtask-names"),
    ("db-outage postgres", "benchmark-and-xtask-names"),
    ("renamed-event-consumer", "benchmark-and-xtask-names"),
    ("renamed-resident-consumer", "benchmark-and-xtask-names"),
    ("renamed-task-consumer", "benchmark-and-xtask-names"),
    ("-p renamed-facade-consumer", "benchmark-and-xtask-names"),
    ("as_actor", "core-method-names"), ("with_current_actor", "core-method-names"),
    ("identity_unavailable", "core-method-names"), ("identity_unavailable_for", "core-method-names"), ("primary_unavailable", "core-method-names"), ("HealthGate::degraded", "core-method-names"),
    ("conn_id", "core-method-names"), ("with_conn_id", "core-method-names"), ("Udp::src", "core-method-names"), ("local_topic_member_count", "core-method-names"),
    ("ErrorSource", "core-method-names"), ("EnvironmentSource", "core-method-names"),
    ("kxed_event::AppCtxEvents", "event-fanout-names"), ("payload_bytes_within", "event-fanout-names"),
    ("DispatchFut", "event-fanout-names"), ("OnFut", "event-fanout-names"), ("DispatchReg", "event-fanout-names"), ("EventCodecReg", "event-fanout-names"),
    ("fabric.cluster_id", "fabric-config-names"), ("KXED__FABRIC__CLUSTER_ID", "fabric-config-names"), ("retire_deadline", "fabric-config-names"), ("KXED__FABRIC__SESSION__RETIRE_DEADLINE", "fabric-config-names"),
    ("FabricConfig::", "fabric-config-names"), ("FabricSection", "fabric-config-names"), ("CLUSTER_SEEDS", "fabric-config-names"), ("FABRIC_PSK_ACCEPT", "fabric-config-names"),
    ("CodecErr", "fabric-config-names"), ("AskErr", "fabric-config-names"), ("AckErr", "fabric-config-names"), ("TopicId::as_str", "fabric-config-names"),
    ("TelemetrySection", "fabric-config-names"), ("HealthChecksSection", "fabric-config-names"), ("ServerSection", "fabric-config-names"), ("ResidentsSection", "fabric-config-names"),
    ("DispatchSection", "fabric-config-names"), ("TasksSection", "fabric-config-names"), ("StaticFilesSection", "fabric-config-names"), ("ConfigPolicySection", "fabric-config-names"),
    ("state_missing", "error-code-names"), ("event_durable_handler_missing", "error-code-names"), ("database_error", "error-code-names"), ("topic_limit", "error-code-names"),
    ("dispatch_encode", "error-code-names"), ("dispatch_decode", "error-code-names"), ("dispatch_reply_encode", "error-code-names"),
    ("http_request", "trace-field-names"),
];

/// 散文或表格（代码块以外）提到名单里的名字时，所在小节要么就是登记的现行小节，要么链接到它。
pub(super) fn check(
    source: &str,
    removed: &[(&str, &str)],
    current: &[(&str, &str)],
) -> Vec<String> {
    let sections = sections(source);
    let titles: BTreeSet<&str> = sections.iter().map(|section| section.title).collect();
    let mut failures = Vec::new();
    let mut reported = HashSet::new();
    for section in &sections {
        for (line, text) in &section.prose {
            for (name, _) in removed.iter().filter(|(name, _)| mentions(text, name)) {
                if !reported.insert((section.title, *name)) {
                    continue;
                }
                let at = format!("{UPGRADING}:{line}: section `{}`", section.title);
                match current.iter().find(|(listed, _)| listed == name) {
                    None => failures.push(format!("{at} mentions the removed API `{name}`, which has no current section; register it in docs_check/upgrading_links.rs")),
                    Some((_, slug)) if !titles.contains(slug) => failures.push(format!("{at} mentions the removed API `{name}`, whose registered current section `{slug}` does not exist")),
                    Some((_, slug)) if *slug != section.title && !section.text.contains(&format!("](#{slug})")) => failures.push(format!("{at} mentions the removed API `{name}` without linking its current section; add [{slug}](#{slug})")),
                    Some(_) => {}
                }
            }
        }
    }
    failures
}

struct Section<'a> {
    title: &'a str,
    text: String,
    prose: Vec<(usize, &'a str)>,
}

fn sections(source: &str) -> Vec<Section<'_>> {
    let mut sections: Vec<Section> = Vec::new();
    let mut fenced = false;
    for (index, line) in source.lines().enumerate() {
        let fence = line.trim_start().starts_with("```");
        if !fenced {
            if let Some(title) = line.strip_prefix("## ") {
                sections.push(Section {
                    title: title.trim(),
                    text: String::new(),
                    prose: Vec::new(),
                });
                continue;
            }
        }
        if let Some(section) = sections.last_mut() {
            section.text.push_str(line);
            section.text.push('\n');
            if !fenced && !fence {
                section.prose.push((index + 1, line));
            }
        }
        if fence {
            fenced = !fenced;
        }
    }
    sections
}
