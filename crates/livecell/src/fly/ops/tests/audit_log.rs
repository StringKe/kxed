use crate::fly::ops::AuditLogResource;
use crate::fly::ResourceContract;
use crate::sdui::{ClosureCtx, Language, MemoryRecords, SchemaComponent, TableState};
use serde_json::json;
use std::sync::Arc;

#[test]
fn empty_state_and_procedures_are_readonly_and_localized() {
    let zh = Language::parse("zh-CN").unwrap();
    assert_eq!(
        AuditLogResource::empty_heading(&Language::default()).as_deref(),
        Some("No audit logs yet")
    );
    assert_eq!(
        AuditLogResource::empty_heading(&zh).as_deref(),
        Some("暂无审计日志")
    );
    let slots = AuditLogResource::procedures().expect("audit log declares procedures");
    assert_eq!(slots.access, Some("ops.audit_log.access"));
    assert_eq!(slots.list, Some("ops.audit_log.list"));
    assert_eq!(slots.find, Some("ops.audit_log.find"));
    assert_eq!(slots.create, None);
    assert_eq!(slots.update, None);
    assert_eq!(slots.delete, None);
}

#[test]
fn audit_log_resource_is_constructible_as_pure_caller() {
    let _ = AuditLogResource::new();
}

#[test]
fn table_exposes_kind_entity_and_actor_filters_and_detail_renders_redacted_summary() {
    let state = TableState::new("audit_logs", Arc::new(MemoryRecords::new([])));
    let table_html = AuditLogResource::table(&state).render_to_string();
    assert!(table_html.contains("kind"), "{table_html}");
    assert!(table_html.contains("entity"), "{table_html}");
    assert!(table_html.contains("actor_id"), "{table_html}");

    let record = json!({
        "id": "42",
        "created_at": "2026-12-03T10:00:00Z",
        "kind": "entity",
        "entity": "users",
        "subject_id": "7",
        "action": "update",
        "actor": "web:1",
        "tenant_id": "acme",
        "redacted_summary": "password_hash, api_secret",
        "changes_pretty": "{\n  \"before\": {\"name\": \"a\"},\n  \"after\": {\"name\": \"b\"},\n  \"redacted\": [\"password_hash\", \"api_secret\"]\n}"
    });
    let detail_html = {
        let mut buf = crate::HtmlBuffer::new();
        let mut assets = crate::AssetCollector::new();
        let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
        AuditLogResource::detail(&record).render_schema(&ClosureCtx::new("", None), &mut sink);
        buf.into_string()
    };
    assert!(
        detail_html.contains("password_hash, api_secret"),
        "{detail_html}"
    );
    assert!(detail_html.contains("before"), "{detail_html}");
    assert!(detail_html.contains("after"), "{detail_html}");
}

#[tokio::test]
async fn audit_log_table_is_refreshable_and_supports_kind_and_entity_quick_filters() {
    use crate::fly::strip_kx_anchors;
    use crate::sdui::{MemoryRecords, RenderCtx, SchemaComponentExt, TableSort, TableState};

    let state = TableState::new(
        "audit_logs",
        MemoryRecords::new([json!({
            "id": "1",
            "created_at": "2026-12-11T23:03:55.142Z",
            "kind": "entity",
            "entity": "user",
            "subject_id": "u-1",
            "action": "create",
            "actor": "web:1",
            "tenant_id": ""
        })]),
    );
    let caps = AuditLogResource::table(&state).capabilities();
    let mut state = state.declare(caps);
    state.read_location("/audit", None);
    state.load().await;

    let zh = Language::parse("zh-CN").unwrap();
    let page_lang = RenderCtx::new("p", 0).with_locale(zh.locale(), zh.catalog());
    let ctx = ClosureCtx::empty().with_page_language(page_lang);
    let html = strip_kx_anchors(&AuditLogResource::table(&state).render_schema_to_string(&ctx));

    assert!(html.contains(&state.reload_action()), "{html}");
    assert!(html.contains(">刷新</button>"), "{html}");
    assert!(
        html.contains("href=\"/audit?audit_logs_f_kind=entity\""),
        "{html}"
    );
    assert!(
        html.contains("href=\"/audit?audit_logs_f_entity=user\""),
        "{html}"
    );
    let _ = TableSort::descending("created_at");
    super::assert_csp_subset(&html);
}
