use crate::fly::ops::{AuditLogPresenter, AuditLogResource};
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

fn changes_with_values_in_every_shape() -> serde_json::Value {
    json!({
        "flag": true,
        "plain": true,
        "nested": {"flag": false, "list": [{"flag": true}]},
        "bad": "oops"
    })
}

#[test]
fn value_format_applies_at_any_depth_by_raw_key_and_none_keeps_the_value() {
    let yes_no = |value: &serde_json::Value| {
        value
            .as_bool()
            .map(|on| if on { "是" } else { "否" }.to_owned())
    };
    let presenter = AuditLogPresenter::new()
        .change_key_labels([("flag", "开关")])
        .change_value_format("flag", yes_no)
        .change_value_format("bad", |_| None);
    assert_eq!(
        presenter.relabel_changes(&changes_with_values_in_every_shape()),
        json!({
            "开关": "是",
            "plain": true,
            "nested": {"开关": "否", "list": [{"开关": "是"}]},
            "bad": "oops"
        })
    );
}

#[test]
fn registering_a_key_again_replaces_its_format_and_debug_lists_the_keys() {
    let presenter = AuditLogPresenter::new()
        .change_value_format("a", |_| Some("old".to_owned()))
        .change_value_format("a", |_| Some("new".to_owned()))
        .change_value_format("b", |_| None);
    assert_eq!(
        presenter.relabel_changes(&json!({"a": 1})),
        json!({"a": "new"})
    );
    assert!(
        format!("{presenter:?}").contains(r#"change_value_format_keys: {"a", "b"}"#),
        "{presenter:?}"
    );
}

#[test]
fn instant_keys_accept_rfc3339_and_epoch_in_the_viewer_timezone_and_leave_the_rest() {
    use crate::fly::panel::{timezone, ViewerTimezone};

    let presenter = AuditLogPresenter::new().change_instant_keys(["at", "other"]);
    let changes = json!({
        "at": "2026-09-05T11:22:33Z",
        "nested": {"at": 1_788_607_353, "other": 1_788_607_353_500_i64},
        "text": "1788607353",
        "garbage": {"at": "not a time"},
        "flag": {"at": true},
        "untouched": 1_788_607_353,
    });
    let shown = |tz: &str| {
        let tz = ViewerTimezone::new(tz).unwrap();
        timezone::scope_sync(&tz, || presenter.relabel_changes(&changes))
    };
    assert_eq!(
        shown("Asia/Shanghai"),
        json!({
            "at": "2026-09-05 19:22:33",
            "nested": {"at": "2026-09-05 19:22:33", "other": "2026-09-05 19:22:33"},
            "text": "1788607353",
            "garbage": {"at": "not a time"},
            "flag": {"at": true},
            "untouched": 1_788_607_353,
        })
    );
    assert_eq!(shown("UTC")["at"], json!("2026-09-05 11:22:33"));
}

#[test]
fn detail_page_shows_formatted_change_values() {
    use crate::fly::panel::{timezone, ViewerTimezone};

    let presenter = AuditLogPresenter::new()
        .change_key_labels([("sso_revoked_before", "单点登录失效时间")])
        .change_instant_keys(["sso_revoked_before"]);
    let changes = json!({"sso_revoked_before": 1_788_607_353});
    let shanghai = ViewerTimezone::new("Asia/Shanghai").unwrap();
    let shown = timezone::scope_sync(&shanghai, || presenter.relabel_changes(&changes));
    let record = json!({
        "id": "1",
        "created_at": "2026-12-03T10:00:00Z",
        "kind": "authz_change",
        "entity": "Employee",
        "subject_id": "7",
        "action": "force_logout",
        "actor": "user:1",
        "changes_pretty": serde_json::to_string_pretty(&shown).unwrap(),
    });
    let mut buf = crate::HtmlBuffer::new();
    let mut assets = crate::AssetCollector::new();
    let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
    AuditLogResource::detail(&record).render_schema(&ClosureCtx::new("", None), &mut sink);
    let html = buf.into_string();
    assert!(html.contains("2026-09-05 19:22:33"), "{html}");
    assert!(html.contains("单点登录失效时间"), "{html}");
    assert!(!html.contains("1788607353"), "{html}");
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
