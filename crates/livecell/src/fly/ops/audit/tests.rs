use super::view::summary_infolist;
use super::*;
use crate::sdui::schema::{SchemaComponent, SchemaComponentExt};
use crate::sdui::{ClosureCtx, Language, RenderOperation, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn record_label_localizes_entity_and_action_and_prefers_custom_labels() {
    let zh = Language::parse("zh-CN").unwrap();
    let builtin_record = json!({
        "id": 42,
        "entity": "user",
        "action": "create"
    });
    assert_eq!(
        AuditLogResource::record_label(&builtin_record, &zh),
        "用户 · 新建 #42"
    );

    let custom_record = json!({
        "id": 99,
        "entity": "order",
        "entity_label": "自定义订单",
        "action": "approve",
        "action_label": "审批通过"
    });
    assert_eq!(
        AuditLogResource::record_label(&custom_record, &zh),
        "自定义订单 · 审批通过 #99"
    );
}

#[test]
fn summary_infolist_localizes_fields_and_renders_millis_timestamp() {
    let zh = Language::parse("zh-CN").unwrap();
    let record = json!({
        "id": 7,
        "created_at": "2026-04-01T08:30:15.456Z",
        "kind": "auth",
        "entity": "user",
        "subject_id": "u-7",
        "action": "login",
        "actor_id": "a-1",
        "actor_label": "管理员甲",
        "tenant_id": "default",
        "request_id": "req-1"
    });
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &record, &viewer, RenderOperation::Direct, false)
        .with_language(zh.locale(), zh.catalog());
    let html = {
        let mut buf = crate::HtmlBuffer::new();
        let mut assets = crate::AssetCollector::new();
        let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
        summary_infolist(&record).render_schema(&ctx, &mut sink);
        crate::fly::strip_kx_anchors(&buf.into_string())
    };
    assert!(html.contains("2026-04-01 08:30:15.456"), "{html}");
    assert!(html.contains("datetime-ms"), "{html}");
    assert!(html.contains("认证事件"), "{html}");
    assert!(html.contains("用户"), "{html}");
    assert!(html.contains("登录"), "{html}");
    assert!(html.contains("管理员甲"), "{html}");
    assert!(html.contains(">默认</dd>"), "{html}");
}

#[tokio::test]
async fn single_tenant_hides_empty_tenant_column_and_enables_view_row_action() {
    use crate::sdui::table::MemoryRecords;

    let mut single_state = TableState::new(
        "audit_logs",
        MemoryRecords::new([json!({
            "id": "1",
            "created_at": "2026-04-01T08:30:15.456Z",
            "kind": "auth",
            "entity": "user",
            "subject_id": "u-1",
            "action": "login",
            "actor": "web:1",
            "tenant_id": ""
        })]),
    );
    single_state.load().await;

    let resource = AuditLogResource::new();
    let single_table = resource.table_for(&single_state);
    assert!(
        !single_table
            .capabilities()
            .declared_columns()
            .contains(&"tenant_id".to_owned()),
        "single-tenant audit table should hide empty tenant_id column"
    );

    let multi_table = AuditLogResource::new()
        .with_multi_tenant(true)
        .table_for(&single_state);
    assert!(
        multi_table
            .capabilities()
            .declared_columns()
            .contains(&"tenant_id".to_owned()),
        "multi-tenant audit table should keep tenant_id column"
    );

    let mut populated_state = TableState::new(
        "audit_logs",
        MemoryRecords::new([json!({
            "id": "2",
            "created_at": "2026-04-01T08:30:15.456Z",
            "kind": "auth",
            "entity": "user",
            "subject_id": "u-2",
            "action": "login",
            "actor": "web:2",
            "tenant_id": "acme"
        })]),
    );
    populated_state.load().await;
    let auto_multi = AuditLogResource::table(&populated_state);
    assert!(
        auto_multi
            .capabilities()
            .declared_columns()
            .contains(&"tenant_id".to_owned()),
        "audit table should show tenant_id when records contain non-empty tenant values"
    );
    assert!(AuditLogResource::should_show_view_row_action());
}

/// 面板排布没有提交按钮：文本与日期输入框不回传就永远进不了查询。
#[tokio::test]
async fn panel_filter_inputs_send_their_value_on_change() {
    use crate::sdui::table::MemoryRecords;

    let mut state = TableState::new("audit_logs", MemoryRecords::new([json!({"id": "1"})]));
    state.load().await;
    let html = AuditLogResource::table(&state).render_schema_to_string(&ClosureCtx::empty());
    for key in [
        "entity",
        "subject_id",
        "actor_id",
        "created_at_from",
        "created_at_to",
    ] {
        let model = format!(
            "data-livecell-model=\"field:$table.audit_logs.f_{key}\" data-livecell-events=\"change\""
        );
        assert!(html.contains(&model), "{key} is not live: {html}");
    }
    for key in ["created_at_from", "created_at_to"] {
        let pick = format!("data-livecell-update=\"field:$table.audit_logs.f_{key}\"");
        assert!(
            html.contains(&pick),
            "{key} calendar pick misses the table: {html}"
        );
    }
}

/// 面板文本筛选回显已生效的值：框里有值，删空回车才会触发 change 并去掉筛选。
#[tokio::test]
async fn panel_text_filters_show_the_applied_value() {
    use crate::sdui::table::MemoryRecords;

    let state = TableState::new("audit_logs", MemoryRecords::new([json!({"id": "1"})]));
    let capabilities = AuditLogResource::table(&state).capabilities();
    let mut state = state.declare(capabilities);
    state.read_query_string(Some("audit_logs_f_actor_id=257"));
    state.load().await;
    let html = AuditLogResource::table(&state).render_schema_to_string(&ClosureCtx::empty());
    let input = html
        .split("<input")
        .find(|tag| tag.contains("name=\"$table.audit_logs.f_actor_id\""))
        .expect("actor filter input");
    assert!(input.contains("value=\"257\""), "{input}");
}

#[test]
fn table_defaults_use_cursor_pagination_with_25_per_page() {
    let defaults = AuditLogResource::table_defaults();
    assert_eq!(defaults.per_page(), 25);
    assert!(defaults.uses_cursor());
}

#[tokio::test]
async fn audit_log_table_and_infolist_render_dubai_wall_time_with_utc_plus_4_title() {
    use crate::fly::panel::ViewerTimezone;
    use crate::sdui::table::MemoryRecords;

    let mut state = TableState::new(
        "audit_logs",
        MemoryRecords::new([json!({
            "id": "10",
            "created_at": "2026-12-11T23:03:55.142Z",
            "kind": "authz_change",
            "entity": "role",
            "subject_id": "r-1",
            "action": "entity_updated",
            "actor": "web:1",
            "tenant_id": ""
        })]),
    );
    state.load().await;

    let dubai = ViewerTimezone::new("Asia/Dubai").expect("valid tz");
    let errors = BTreeMap::new();
    let empty = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &empty, &viewer, RenderOperation::Direct, false);

    let table_html = crate::fly::panel::timezone::scope_sync(&dubai, || {
        let mut buf = crate::HtmlBuffer::new();
        let mut assets = crate::AssetCollector::new();
        let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
        AuditLogResource::new()
            .table_for(&state)
            .render_schema(&ctx, &mut sink);
        crate::fly::strip_kx_anchors(&buf.into_string())
    });
    assert!(
        table_html.contains(r#"datetime="2026-12-11T23:03:55.142Z""#),
        "{table_html}"
    );
    assert!(
        table_html.contains(r#"data-livecell-local-time="datetime-ms""#),
        "{table_html}"
    );
    assert!(
        table_html.contains(r#"data-livecell-tz="Asia/Dubai""#),
        "{table_html}"
    );
    assert!(
        table_html.contains(r#"title="2026-12-12 03:03:55 UTC+04:00""#),
        "{table_html}"
    );
    assert!(
        table_html.contains(">2026-12-12 03:03:55.142</time>"),
        "{table_html}"
    );
    assert!(
        !table_html.contains("23:03:55 UTC\""),
        "must not emit raw UTC title without business offset: {table_html}"
    );

    let record = state.records()[0].value().clone();
    let detail_ctx =
        ClosureCtx::for_render(&errors, &record, &viewer, RenderOperation::Direct, false);
    let detail_html = crate::fly::panel::timezone::scope_sync(&dubai, || {
        let mut buf = crate::HtmlBuffer::new();
        let mut assets = crate::AssetCollector::new();
        let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
        summary_infolist(&record).render_schema(&detail_ctx, &mut sink);
        crate::fly::strip_kx_anchors(&buf.into_string())
    });
    assert!(
        detail_html.contains(r#"datetime="2026-12-11T23:03:55.142Z""#),
        "{detail_html}"
    );
    assert!(
        detail_html.contains(r#"title="2026-12-12 03:03:55 UTC+04:00""#),
        "{detail_html}"
    );
    assert!(
        detail_html.contains(">2026-12-12 03:03:55.142</time>"),
        "{detail_html}"
    );
}
