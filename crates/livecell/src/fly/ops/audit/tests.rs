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
    // 详情徽标与列表用同一份颜色映射。
    assert!(
        html.contains(r#"kxed-color-warning" data-variant="light">认证事件<"#),
        "{html}"
    );
    assert!(
        html.contains(r#"kxed-color-info" data-variant="light">登录<"#),
        "{html}"
    );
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

/// 面板排布没有提交按钮：文本与起止日期输入框均须绑定 change 回传；日历点选与预设经双键区间控件写入双端并由 `dateRangePlugin` 批量提交。
#[tokio::test]
async fn panel_filter_inputs_send_their_value_on_change() {
    use crate::sdui::table::MemoryRecords;

    let mut state = TableState::new("audit_logs", MemoryRecords::new([json!({"id": "1"})]));
    state.load().await;
    let html = AuditLogResource::table(&state).render_schema_to_string(&ClosureCtx::empty());
    let inputs: Vec<&str> = html
        .split("<input")
        .skip(1)
        .filter_map(|rest| rest.split('>').next())
        .collect();
    for key in [
        "entity",
        "subject_id",
        "actor_id",
        "created_at_from",
        "created_at_to",
    ] {
        let model = format!("data-livecell-model=\"field:$table.audit_logs.f_{key}\"");
        let tag = inputs
            .iter()
            .find(|tag| tag.contains(&model))
            .unwrap_or_else(|| panic!("{key} input missing in: {html}"));
        assert!(
            tag.contains("data-livecell-events=\"change\""),
            "{key} is not live on change: {tag}"
        );
    }
    assert!(
        html.contains("data-livecell-date-range=\"\"")
            && html.contains("data-kxed-range-mode=\"dual\""),
        "created_at filter must render dual date-range picker: {html}"
    );
    assert!(
        inputs
            .iter()
            .any(|tag| tag.contains("data-kxed-range-part=\"start\"")
                && tag.contains("field:$table.audit_logs.f_created_at_from")),
        "missing start range input: {html}"
    );
    assert!(
        inputs
            .iter()
            .any(|tag| tag.contains("data-kxed-range-part=\"end\"")
                && tag.contains("field:$table.audit_logs.f_created_at_to")),
        "missing end range input: {html}"
    );
    assert!(
        html.contains("data-kxed-range-date=\"") && html.contains("data-kxed-range-preset=\""),
        "created_at dual picker must expose calendar day and preset triggers: {html}"
    );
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

/// 对象筛选按表格上的写法也能命中：内置展示名在任一语言下、登记的展示名（忽略大小写），原文始终保留。
#[test]
fn entity_filter_text_maps_display_labels_to_raw_entities() {
    use crate::fly::ops::{audit_entity_candidates, AuditLogPresenter};

    let languages = [
        Language::parse("en").unwrap(),
        Language::parse("zh-CN").unwrap(),
    ];
    let presenter = AuditLogPresenter::new()
        .entity_label("gw_articles", "文章")
        .entity_label("gw_banners", "Banner");
    let candidates = |text| audit_entity_candidates(text, Some(&presenter), &languages);
    assert_eq!(candidates("文章"), ["gw_articles", "文章"]);
    assert_eq!(candidates(" banner "), ["banner", "gw_banners"]);
    assert_eq!(
        candidates("用户"),
        ["User", "kxed_users", "user", "users", "用户"]
    );
    assert_eq!(candidates("tenant"), ["Tenant", "kxed_tenants", "tenant"]);
    assert_eq!(candidates("orders"), ["orders"]);
    assert!(candidates("  ").is_empty());
}

/// 表格显示的 `类型:id` 与裸 id 都要命中；类型可带 `::`，id 可含 `:`，所以整串当 id 的候选始终在。
#[test]
fn actor_filter_text_yields_typed_and_bare_candidates() {
    use crate::fly::ops::AuditActorMatch;

    let pairs = |text| {
        AuditActorMatch::candidates(text)
            .into_iter()
            .map(|actor| (actor.actor_type, actor.actor_id))
            .collect::<Vec<_>>()
    };
    let typed = |actor_type: &str, id: &str| (Some(actor_type.to_owned()), id.to_owned());
    let bare = |id: &str| (None, id.to_owned());
    assert_eq!(
        pairs("employee:257"),
        [bare("employee:257"), typed("employee", "257")]
    );
    assert_eq!(pairs("257"), [bare("257")]);
    assert_eq!(
        pairs("App::User:urn:x"),
        [bare("App::User:urn:x"), typed("App::User", "urn:x")]
    );
    assert_eq!(pairs("urn:x"), [bare("urn:x"), typed("urn", "x")]);
    assert_eq!(pairs(":5"), [bare(":5")]);
    assert!(pairs(" ").is_empty());
}

#[test]
fn table_defaults_use_cursor_pagination_with_25_per_page() {
    use crate::sdui::table::MemoryRecords;

    let defaults = AuditLogResource::table_defaults();
    assert_eq!(defaults.per_page(), 25);
    assert!(defaults.uses_cursor());
    assert_eq!(defaults.sort(), Some(&TableSort::descending("created_at")));

    let state = TableState::new("audit_logs", MemoryRecords::new([]));
    let caps = AuditLogResource::table(&state).capabilities();
    assert!(caps.allows_sort("created_at"));
}

#[tokio::test]
async fn audit_log_table_renders_denied_kind_with_label_and_filter_option() {
    use crate::sdui::table::MemoryRecords;

    let mut state = TableState::new(
        "audit_logs",
        MemoryRecords::new([json!({
            "id": "11",
            "created_at": "2026-12-11T23:03:55.142Z",
            "kind": "denied",
            "entity": "Order",
            "subject_id": "o-1",
            "action": "delete",
            "actor": "web:1",
            "tenant_id": ""
        })]),
    );
    state.load().await;

    let errors = BTreeMap::new();
    let empty = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &empty, &viewer, RenderOperation::Direct, false);
    let mut buf = crate::HtmlBuffer::new();
    let mut assets = crate::AssetCollector::new();
    let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
    AuditLogResource::new()
        .table_for(&state)
        .render_schema(&ctx, &mut sink);
    let html = buf.into_string();
    assert!(
        html.contains(r#"class="kxed-badge kxed-color-danger" data-variant="light">Denied<"#),
        "{html}"
    );
    assert!(html.contains(r#"denied" x-on:click"#), "{html}");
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

#[tokio::test]
async fn audit_log_resource_with_presenter_renders_extra_columns_and_request_id_filter() {
    use crate::fly::ops::{AuditLogExtraColumn, AuditLogPresenter};
    use crate::sdui::table::MemoryRecords;
    use crate::sdui::Color;

    let presenter = AuditLogPresenter::new()
        .with_extra_column(
            AuditLogExtraColumn::badge("result", "执行结果")
                .labels([("succeeded", "成功"), ("failed", "失败")])
                .colors([("succeeded", Color::Success), ("failed", Color::Danger)]),
        )
        .with_extra_column(AuditLogExtraColumn::text("reason", "失败原因"));
    let mut state = TableState::new(
        "audit_logs",
        MemoryRecords::new([json!({
            "id": "11",
            "created_at": "2026-12-12T08:00:00Z",
            "kind": "record",
            "entity": "gamestore_sites",
            "subject_id": "100",
            "action": "go_live",
            "actor": "employee:42",
            "actor_label": "王小明",
            "request_id": "req-888",
            "extras": { "result": "failed", "reason": "域名未验证" }
        })]),
    );
    state.load().await;
    let errors = BTreeMap::new();
    let empty = json!({});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &empty, &viewer, RenderOperation::Direct, false);
    let mut buf = crate::HtmlBuffer::new();
    let mut assets = crate::AssetCollector::new();
    let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
    AuditLogResource::new()
        .with_presenter(presenter)
        .table_for(&state)
        .render_schema(&ctx, &mut sink);
    let html = crate::fly::strip_kx_anchors(&buf.into_string());
    assert!(html.contains("执行结果"), "{html}");
    assert!(html.contains("失败原因"), "{html}");
    assert!(html.contains("失败"), "{html}");
    assert!(html.contains("域名未验证"), "{html}");
    assert!(html.contains("request_id"), "{html}");
}
