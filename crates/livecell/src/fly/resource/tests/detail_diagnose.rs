//! 详情页就近投影自动收集与缺键/布尔回退诊断测试：覆盖 `detail()`/`needs_fields`/`projected_fields`、
//! 真实 `0`/`false`/`""` 与缺失键区分、未声明敏感列排除及自定义漏键 `record_value` 诊断。

use crate::fly::resource::{
    DetailFieldStatus, ResourceAccess, ResourceContract, ResourceReply, diagnose_detail_projection,
};
use crate::sdui::{
    BooleanEntry, ClosureCtx, Infolist, RenderSink, Schema, SchemaComponent, Section, TextEntry,
    TextInput, Viewer,
};
use serde_json::{Value, json};

/// 仅在 `detail()` 声明展示，不写 `detail_fields()` 也不重写 `record_value()`。
struct AutoProjectedComment;

impl ResourceContract for AutoProjectedComment {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "自动投影评论".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("body").label("内容"))
    }

    fn detail(record: &Value) -> Schema {
        Schema::new().component(
            Section::make("评论详情").schema(
                Schema::new().component(
                    Infolist::make(record.clone())
                        .entry(TextEntry::make("body").label("内容"))
                        .entry(
                            BooleanEntry::make("is_reply")
                                .label("是否回复")
                                .placeholder("未知"),
                        )
                        .entry(TextEntry::make("reply_count").label("回复数"))
                        .entry(TextEntry::make("tag").label("标签").placeholder("无标签"))
                        .entry(TextEntry::make("note").label("备注"))
                        .entry(TextEntry::make("ghost_key").label("不存在键")),
                ),
            ),
        )
    }

    fn access(&self, _: &Viewer, _: Option<&u64>) -> impl ResourceReply<ResourceAccess> {
        async { Ok(ResourceAccess::all()) }
    }
}

/// 手写漏键 `record_value` 的资源：模拟自定义投影遗漏详情字段，用于校验缺键诊断。
struct LeakyCustomProjectionComment;

impl ResourceContract for LeakyCustomProjectionComment {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "漏键投影评论".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("body").label("内容"))
    }

    fn detail(record: &Value) -> Schema {
        AutoProjectedComment::detail(record)
    }

    fn record_value(record: &Value) -> Value {
        json!({
            "id": record.get("id").cloned().unwrap_or(Value::Null),
            "body": record.get("body").cloned().unwrap_or(Value::Null),
        })
    }

    fn access(&self, _: &Viewer, _: Option<&u64>) -> impl ResourceReply<ResourceAccess> {
        async { Ok(ResourceAccess::all()) }
    }
}

struct CustomBadgeComponent {
    record: Value,
}

impl SchemaComponent for CustomBadgeComponent {
    fn render_schema(&self, _ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let code = self
            .record
            .get("meta")
            .and_then(|m| m.get("tier"))
            .and_then(Value::as_str)
            .unwrap_or("missing");
        sink.buf.push_escaped(&format!("tier:{code}"));
    }

    fn projected_fields(&self) -> Vec<String> {
        vec!["meta.tier".to_owned()]
    }
}

struct NearbyDepsResource;

impl ResourceContract for NearbyDepsResource {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "就近依赖".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }

    fn detail(record: &Value) -> Schema {
        Schema::new()
            .needs_fields(["audit.flags"])
            .component(
                Infolist::make(record.clone()).entry(
                    TextEntry::make("amount")
                        .needs_fields(["currency"])
                        .format_state_using(|ctx: &ClosureCtx<'_>| {
                            let cur = ctx.get("currency").and_then(Value::as_str).unwrap_or("?");
                            let amt = crate::sdui::cell_text(ctx.get("amount"));
                            format!("{cur} {amt}")
                        }),
                ),
            )
            .component(CustomBadgeComponent {
                record: record.clone(),
            })
    }

    fn access(&self, _: &Viewer, _: Option<&u64>) -> impl ResourceReply<ResourceAccess> {
        async { Ok(ResourceAccess::all()) }
    }
}

#[test]
fn boolean_entry_distinguishes_missing_and_invalid_from_explicit_false() {
    let record = json!({
        "explicit_true": true,
        "explicit_false": false,
        "explicit_null": null,
        "empty_text": "",
        "garbage": "maybe"
    });
    let html = crate::fly::strip_kx_anchors(
        &Infolist::make(record)
            .entry(BooleanEntry::make("explicit_true").placeholder("未知"))
            .entry(BooleanEntry::make("explicit_false").placeholder("未知"))
            .entry(BooleanEntry::make("missing_key").placeholder("未知"))
            .entry(BooleanEntry::make("explicit_null").placeholder("未知"))
            .entry(BooleanEntry::make("empty_text").placeholder("未知"))
            .entry(BooleanEntry::make("garbage").placeholder("未知"))
            .render_to_string(),
    );

    assert_eq!(html.matches("<span>true</span>").count(), 1, "{html}");
    assert_eq!(html.matches("<span>false</span>").count(), 1, "{html}");
    assert_eq!(
        html.matches("<span class=\"kxed-infolist-placeholder\">未知</span>")
            .count(),
        4,
        "{html}"
    );
}

#[test]
fn detail_entries_auto_project_zero_false_empty_and_exclude_internal_secrets() {
    let record = json!({
        "id": 1,
        "body": "Hello",
        "is_reply": false,
        "reply_count": 0,
        "tag": "",
        "note": null,
        "internal_secret": "TOP_SECRET_TOKEN"
    });

    let projected = AutoProjectedComment::record_value(&record);
    assert_eq!(projected["reply_count"], json!(0));
    assert_eq!(projected["is_reply"], json!(false));
    assert_eq!(projected["tag"], json!(""));
    assert_eq!(projected["note"], Value::Null);
    assert!(
        projected.get("internal_secret").is_none(),
        "未声明敏感列必须继续排除: {projected}"
    );

    let html = crate::fly::strip_kx_anchors(
        &AutoProjectedComment::detail(&projected).render_to_string(&ClosureCtx::empty()),
    );
    assert!(html.contains(">0</dd>"), "真实 0 不得渲染为占位符: {html}");
    assert!(
        html.contains("<span>false</span>"),
        "真实 false 不得渲染为占位符: {html}"
    );

    let report = diagnose_detail_projection::<AutoProjectedComment>(&record);
    assert!(!report.has_missing_declarations(), "{}", report.summary());
    assert!(
        report
            .fields
            .iter()
            .any(|f| f.name == "reply_count" && f.status == DetailFieldStatus::Present)
    );
    assert!(
        report
            .fields
            .iter()
            .any(|f| f.name == "note" && f.status == DetailFieldStatus::NullValue)
    );
    assert!(
        report
            .fields
            .iter()
            .any(|f| f.name == "ghost_key" && f.status == DetailFieldStatus::MissingInRecord)
    );
}

#[test]
fn entry_schema_and_custom_component_nearby_fields_join_default_projection() {
    let record = json!({
        "id": 2,
        "name": "Ada",
        "amount": 0,
        "currency": "CNY",
        "meta": { "tier": "vip", "secret": "drop-me" },
        "audit": { "flags": true },
        "password_hash": "nope"
    });

    let projected = NearbyDepsResource::record_value(&record);
    assert_eq!(projected["amount"], json!(0));
    assert_eq!(projected["currency"], json!("CNY"));
    assert_eq!(projected["meta"]["tier"], json!("vip"));
    assert_eq!(projected["audit"]["flags"], json!(true));
    assert!(projected["meta"].get("secret").is_none());
    assert!(projected.get("password_hash").is_none());

    let html = crate::fly::strip_kx_anchors(
        &NearbyDepsResource::detail(&projected).render_to_string(&ClosureCtx::empty()),
    );
    assert!(html.contains("CNY 0"), "{html}");
    assert!(html.contains("tier:vip"), "{html}");
}

#[test]
fn detail_projection_diagnosis_flags_undeclared_and_bool_fallback_without_leaking_values() {
    let record = json!({
        "id": 1,
        "body": "SENSITIVE_BODY_TEXT",
        "is_reply": true,
        "reply_count": 3,
        "note": null,
        "internal_secret": "TOP_SECRET_TOKEN"
    });

    // 自定义 record_value 漏掉了 is_reply/reply_count/note：is_reply 渲染为占位「未知」而非 false，诊断精准报告且不泄值。
    let projected = LeakyCustomProjectionComment::record_value(&record);
    let html = crate::fly::strip_kx_anchors(
        &LeakyCustomProjectionComment::detail(&projected).render_to_string(&ClosureCtx::empty()),
    );
    assert!(
        html.contains("<span class=\"kxed-infolist-placeholder\">未知</span>"),
        "{html}"
    );
    assert!(!html.contains("<span>false</span>"), "{html}");

    let report = diagnose_detail_projection::<LeakyCustomProjectionComment>(&record);
    assert!(report.has_missing_declarations());
    assert_eq!(
        report.undeclared_fields(),
        vec!["is_reply", "reply_count", "note"]
    );
    assert_eq!(report.bool_fallback_fields(), vec!["is_reply"]);
    assert!(
        report
            .fields
            .iter()
            .any(|f| f.name == "ghost_key" && f.status == DetailFieldStatus::MissingInRecord)
    );

    let summary = report.summary();
    assert!(
        summary.contains("is_reply: undeclared_dropped (bool_fallback_risk)"),
        "{summary}"
    );
    assert!(!summary.contains("SENSITIVE_BODY_TEXT"), "{summary}");
    assert!(!summary.contains("TOP_SECRET_TOKEN"), "{summary}");
}
