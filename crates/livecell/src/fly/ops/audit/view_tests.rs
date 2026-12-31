use super::*;
use crate::sdui::schema::{SchemaComponent, SchemaComponentExt};
use crate::sdui::table::MemoryRecords;
use crate::sdui::{ClosureCtx, Language, RenderOperation, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn zh() -> Language {
    Language::parse("zh-CN").unwrap()
}

fn render_with<T: SchemaComponent>(component: &T, record: &Value) -> String {
    let zh = zh();
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, record, &viewer, RenderOperation::Direct, false)
        .with_language(zh.locale(), zh.catalog());
    crate::fly::strip_kx_anchors(&component.render_schema_to_string(&ctx))
}

fn header(kind: &str) -> String {
    use crate::sdui::{RenderCtx, RenderSsr, ResourcePage};

    let record =
        json!({ "kind": kind, "actor": "system", "created_at": "2026-12-11T23:03:55.417Z" });
    let page =
        AuditLogResource::record_heading(&record, &zh()).apply(ResourcePage::make("x"), None);
    let mut buf = crate::HtmlBuffer::new();
    let mut assets = crate::AssetCollector::new();
    let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
    page.render(RenderCtx::new("p", 0), "").render_to(&mut sink);
    crate::fly::strip_kx_anchors(&buf.into_string())
}

#[test]
fn detail_heading_shows_kind_badge_and_actor_with_time() {
    let html = header("authz_change");
    assert!(html.contains("系统 操作于 "), "{html}");
    assert!(html.contains(":55.417</p>"), "{html}");
    let badge = |kind: &str, label: &str, color: &str| {
        let html = header(kind);
        assert!(
            html.contains(&format!("kxed-color-{color}")) && html.contains(label),
            "{kind}: {html}"
        );
    };
    badge("authz_change", "权限变更", "primary");
    badge("entity", "数据变更", "gray");
    badge("auth", "认证事件", "info");
    badge("denied", "越权拒绝", "danger");
    badge("record", "业务操作", "gray");
}

#[tokio::test]
async fn action_badges_use_one_color_scheme_in_the_list() {
    let row = |action: &str| {
        json!({ "id": action, "created_at": "2026-12-11T23:03:55Z", "kind": "authz_change",
            "entity": "App", "action": action, "actor": "system" })
    };
    let actions = [
        ("entity_created", "success"),
        ("edge_granted", "success"),
        ("entity_updated", "info"),
        ("edge_revoked", "danger"),
        ("entity_deleted", "danger"),
        ("role_migrated", "gray"),
    ];
    let mut state = TableState::new(
        "audit_logs",
        MemoryRecords::new(actions.map(|(action, _)| row(action))),
    );
    state.load().await;
    let html = render_with(&AuditLogResource::table(&state), &json!({}));
    for (action, color) in actions {
        let label = match action {
            "entity_created" => "创建实体",
            "edge_granted" => "授予权限",
            "entity_updated" => "更新实体",
            "edge_revoked" => "撤销权限",
            "entity_deleted" => "删除实体",
            _ => "迁移角色",
        };
        let badge = format!(r#"kxed-color-{color}" data-variant="light">{label}<"#);
        assert!(html.contains(&badge), "{action}: {html}");
        assert!(
            !html.contains(&format!(r#"data-kxed-tooltip-text="{action}""#)),
            "{action}: {html}"
        );
    }
}

#[tokio::test]
async fn list_merges_subject_with_entity_and_keeps_secondary_filters_addressable() {
    let mut state = TableState::new(
        "audit_logs",
        MemoryRecords::new([json!({
            "id": "1", "created_at": "2026-12-11T23:03:55Z", "kind": "entity",
            "entity": "App", "subject_id": "gw_isobay", "subject_label": "Isobay 浏览器总控",
            "action": "update", "actor": "system", "actor_label": "system"
        })]),
    );
    state.load().await;
    let table = AuditLogResource::table(&state);
    let html = render_with(&table, &json!({}));
    assert!(html.contains("Isobay 浏览器总控"), "{html}");
    assert!(html.contains("应用"), "{html}");
    assert!(html.contains("搜索表名或完整记录标识"), "{html}");
    assert!(html.contains(">系统<"), "{html}");
    let capabilities = table.capabilities();
    for key in [
        "kind",
        "action",
        "created_at_from",
        "created_at_to",
        "entity",
        "subject_id",
        "actor_id",
        "request_id",
    ] {
        assert!(capabilities.allows_filter(key), "{key}");
    }
}

#[tokio::test]
async fn a_row_click_opens_the_entry_without_a_trailing_view_action() {
    use crate::fly::ListPage;
    use crate::sdui::{
        ComponentFuture, LiveResult, LivecellRuntime, ProcedureInfo, ProcedureKind, ProcedureRunner,
    };
    use std::any::Any;
    use std::sync::Arc;

    struct OneEntry;

    impl ProcedureRunner for OneEntry {
        fn call<'a>(
            &'a self,
            _: &'a Viewer,
            name: &'a str,
            _: Value,
        ) -> ComponentFuture<'a, LiveResult<Value>> {
            Box::pin(async move {
                match name {
                    "ops.audit_log.access" => Ok(json!(["list", "view"])),
                    "ops.audit_log.list" => Ok(json!({
                        "data": [{"id": "41", "created_at": "2026-12-11T23:03:55Z",
                            "kind": "entity", "entity": "user", "action": "update"}],
                        "meta": {"has_more": false, "next_cursor": null}
                    })),
                    _ => Ok(Value::Null),
                }
            })
        }

        fn admit_many<'a>(
            &'a self,
            _: &'a Viewer,
            _: &'a str,
            keys: Vec<Value>,
        ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
            Box::pin(async move { Ok(vec![true; keys.len().max(1)]) })
        }

        fn validate<'a>(
            &'a self,
            _: &'a Viewer,
            _: &'a str,
            _: Value,
        ) -> ComponentFuture<'a, LiveResult> {
            Box::pin(async { Ok(()) })
        }

        fn describe(&self, name: &str) -> Option<ProcedureInfo> {
            Some(ProcedureInfo::new(
                ProcedureKind::Mutation,
                false,
                name != "ops.audit_log.list",
            ))
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(OneEntry)));
    runtime
        .page("/audit-logs", || ListPage::make(AuditLogResource::new()))
        .unwrap();

    // 第二个地址用列设置只留类型列，记录时间被收起。
    for path in ["/audit-logs", "/audit-logs?audit_logs_cols=kind"] {
        let mounted = runtime
            .test(path, Viewer::authenticated("ops"))
            .await
            .unwrap();
        let html = crate::fly::strip_kx_anchors(mounted.html());
        let row = &html[html.find("data-livecell-key=\"row:41\"").expect("row")..];
        let row = &row[..row.find("</tr>").expect("row end")];
        assert!(row.contains("data-kxed-row-link"), "{path}: {row}");
        assert!(row.contains("/audit-logs/41"), "{path}: {row}");
        assert!(!row.contains(">View<"), "{path}: {row}");
    }
}

#[test]
fn detail_changes_section_lists_redacted_fields() {
    let record = json!({
        "id": 1, "created_at": "2026-12-11T23:03:55Z", "kind": "entity", "entity": "user",
        "action": "update", "actor": "system", "redacted_summary": "password, token",
        "changes_pretty": "{}"
    });
    let html = render_with(&AuditLogResource::detail(&record), &record);
    assert!(html.contains("改动内容"), "{html}");
    assert!(html.contains("脱敏字段"), "{html}");
    assert!(html.contains("password, token"), "{html}");
}

#[test]
fn detail_change_table_lists_before_and_after_with_count() {
    let mut record = json!({
        "id": 1, "kind": "entity", "entity": "user", "action": "update", "actor": "system",
        "change_compared": true,
        "change_rows": [
            {"field": "primary_color", "before": "#1fc977", "after": "#20e68a"},
            {"field": "big_wins", "before": false, "after": true},
            {"field": "note", "before": "x", "after": null}
        ],
        "changes_pretty": "{}"
    });
    let html = render_with(&AuditLogResource::detail(&record), &record);
    for text in [
        "改动前",
        "改动后",
        "3 项",
        "停用",
        "启用",
        "--kxed-infolist-swatch:#20e68a",
        "原始记录",
    ] {
        assert!(html.contains(text), "{text}: {html}");
    }

    record["change_compared"] = json!(false);
    let html = render_with(&AuditLogResource::detail(&record), &record);
    assert!(html.contains("内容") && !html.contains("改动前"), "{html}");
}
