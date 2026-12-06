use crate::fly::account::{Operators, OperatorsError};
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
fn audit_log_scope_requires_valid_operator_roles() {
    let none: [&str; 0] = [];
    assert_eq!(
        AuditLogResource::new(Operators::in_tenant("ops", none)).err(),
        Some(OperatorsError::NoRoles)
    );
    assert!(AuditLogResource::new(Operators::in_tenant("ops", ["operator"])).is_ok());
}

#[test]
fn table_exposes_kind_entity_and_actor_filters_and_detail_renders_redacted_summary() {
    let state = TableState::new("audit_logs", Arc::new(MemoryRecords::new([])));
    let table_html = AuditLogResource::table(&state).render().into_string();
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
    let detail_html = AuditLogResource::detail(&record)
        .render_schema(&ClosureCtx::new("", None))
        .into_string();
    assert!(
        detail_html.contains("password_hash, api_secret"),
        "{detail_html}"
    );
    assert!(detail_html.contains("before"), "{detail_html}");
    assert!(detail_html.contains("after"), "{detail_html}");
}
