use super::*;
use crate::plugin::AppState;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct FakeCacheContributor;

impl TraceContributor for FakeCacheContributor {
    fn panels(&self) -> Vec<TracePanelDescriptor> {
        vec![
            TracePanelDescriptor::new("cache", "debug-panel-cache", "Cache")
                .with_category(TracePanelCategory::Data)
                .with_order(50)
                .with_columns(vec![
                    TraceColumnSpec::new("event", "debug-col-op", "Op")
                        .with_format(TraceColumnFormat::Badge),
                    TraceColumnSpec::new("key", "debug-col-key", "Key")
                        .with_format(TraceColumnFormat::Code),
                ]),
        ]
    }
}

#[tokio::test]
async fn disabled_scope_skips_closure_without_allocating() {
    assert!(!is_recording());
    assert!(current_session().is_none());
    assert!(current_injection().is_none());

    let called = AtomicBool::new(false);
    record_with(|| {
        called.store(true, Ordering::SeqCst);
        TraceEntry::new("cache", "get", "user:1")
    });
    assert!(!called.load(Ordering::SeqCst));
}

#[tokio::test]
async fn scope_records_redacts_and_enforces_limits() {
    let limits = DebugTraceLimits {
        max_spans: 2,
        max_entries_per_panel: 2,
        max_logs: 1,
        max_bytes: 16 * 1024,
    };
    let session = Arc::new(DebugTraceSession::new(
        "trace-01".to_owned(),
        "admin:1".to_owned(),
        "/_debug".to_owned(),
        "zh-CN".to_owned(),
        "GET".to_owned(),
        "/admin/users".to_owned(),
        "req-1".to_owned(),
        limits,
        TraceThresholds::default(),
    ));

    scope(session.clone(), async {
        assert!(is_recording());
        record_with(|| {
            TraceEntry::new("sql", "query", "SELECT * FROM users WHERE id = ?")
                .with_duration_us(12_500)
                .with_group_key("SELECT * FROM users WHERE id = ?")
                .with_field("password", "hunter2")
                .with_field("token", "Bearer abc.def.ghi")
                .with_field("rows", 3)
        });
        record(
            TraceEntry::new("sql", "query", "SELECT * FROM users WHERE id = ?")
                .with_duration_us(8_000)
                .with_group_key("SELECT * FROM users WHERE id = ?"),
        );
        // 超出 max_entries_per_panel=2 应被截断。
        record(TraceEntry::new("sql", "query", "SELECT 1"));

        record_log(TraceLogRecord {
            offset_us: 100,
            level: "WARN".to_owned(),
            target: "app".to_owned(),
            message: "slow query".to_owned(),
            fields: BTreeMap::from([("api_key".to_owned(), json!("sk-live-secret"))]),
        });
        record_log(TraceLogRecord {
            offset_us: 200,
            level: "ERROR".to_owned(),
            target: "app".to_owned(),
            message: "dropped log".to_owned(),
            fields: BTreeMap::new(),
        });

        let inj = current_injection().expect("injection available inside scope");
        assert_eq!(inj.trace_id, "trace-01");
        assert_eq!(inj.summary.badges.get("sql").map(String::as_str), Some("2"));
    })
    .await;

    assert!(!is_recording());
    let snap = session.snapshot();
    assert!(snap.truncated);
    assert_eq!(snap.logs.len(), 1);
    assert_eq!(
        snap.logs[0].fields.get("api_key"),
        Some(&json!(redact::REDACTED))
    );
    let sql = snap.panels.get("sql").expect("sql entries recorded");
    assert_eq!(sql.len(), 2);
    assert_eq!(
        sql[0].fields.get("password"),
        Some(&json!(redact::REDACTED))
    );
    assert_eq!(sql[0].fields.get("token"), Some(&json!(redact::REDACTED)));
    assert_eq!(sql[0].fields.get("rows"), Some(&json!(3)));
}

#[test]
fn registry_registers_and_summarizes_plugin_panels() {
    let state = AppState::default();
    let registry = TraceRegistry::for_state(&state).unwrap();
    registry.register(Arc::new(FakeCacheContributor));

    let panels = registry.panels();
    assert_eq!(panels.len(), 1);
    assert_eq!(panels[0].id, "cache");

    let entries = vec![
        TraceEntry::new("cache", "get", "user:1")
            .with_duration_us(300)
            .with_group_key("user:*"),
        TraceEntry::new("cache", "get", "user:2")
            .with_duration_us(700)
            .with_group_key("user:*"),
    ];
    let summary = registry.summarize_panel("cache", &entries, &TraceThresholds::default());
    assert_eq!(summary.count, 2);
    assert_eq!(summary.total_duration_us, 1000);
    assert_eq!(summary.groups.len(), 1);
    assert_eq!(summary.groups[0].count, 2);
}

#[test]
fn redaction_cleans_sql_cookies_urls_and_secrets() {
    let template = redact::redact_sql_template(
        "SELECT * FROM users WHERE email = 'alice@example.com' AND age > 42 AND raw = 0xdeadbeef",
    );
    assert_eq!(
        template,
        "SELECT * FROM users WHERE email = ? AND age > ? AND raw = ?"
    );

    assert_eq!(
        redact::redact_sql_param(Some("password_hash"), "abc"),
        redact::REDACTED
    );
    assert_eq!(redact::redact_sql_param(Some("user_id"), "42"), "42");

    let cookies = redact::redact_cookie_header("kxed_session=secret123; theme=dark");
    assert_eq!(
        cookies,
        vec![("kxed_session".to_owned(), 9), ("theme".to_owned(), 4),]
    );

    let set_cookie =
        redact::redact_set_cookie_header("kxed_session=topsecret; HttpOnly; Secure; SameSite=Lax");
    assert_eq!(
        set_cookie,
        "kxed_session=[REDACTED]; HttpOnly; Secure; SameSite=Lax"
    );

    let clean_url = redact::redact_url(
        "https://user:pass@api.example.com/v1/orders?token=abc&page=2&api_key=xyz",
    );
    assert!(!clean_url.contains("pass"));
    assert!(!clean_url.contains("abc"));
    assert!(!clean_url.contains("xyz"));
    assert!(clean_url.contains("page=2"));

    let clean_rel = redact::redact_url("/callback?token=secret99&page=3");
    assert!(!clean_rel.contains("secret99"));
    assert!(clean_rel.starts_with("/callback?"));
    assert!(clean_rel.contains("page=3"));
}

#[tokio::test]
async fn passive_session_records_entries_without_html_injection() {
    let session = Arc::new(
        DebugTraceSession::new(
            "inspect-01".to_owned(),
            "inspect:local".to_owned(),
            "/inspect".to_owned(),
            "en".to_owned(),
            "GET".to_owned(),
            "/".to_owned(),
            "req-passive".to_owned(),
            DebugTraceLimits::default(),
            TraceThresholds::default(),
        )
        .with_html_injection(false),
    );

    scope(Arc::clone(&session), async {
        assert!(is_recording());
        assert!(current_injection().is_none());
        record(TraceEntry::new("web_ssr", "render", "/"));
    })
    .await;

    let snap = session.snapshot();
    assert_eq!(snap.panels.get("web_ssr").map(Vec::len), Some(1));
}
