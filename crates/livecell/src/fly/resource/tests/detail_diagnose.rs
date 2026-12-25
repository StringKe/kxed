//! P0 详情缺值与布尔回退诊断测试：验证缺失键与显式 `false` 区分展示、开发期漏项诊断报告且绝不泄露真实值。

use crate::fly::resource::{
    DetailFieldStatus, ResourceAccess, ResourceContract, ResourceReply, diagnose_detail_projection,
};
use crate::sdui::{
    BooleanEntry, ClosureCtx, Infolist, Schema, Section, TextEntry, TextInput, Viewer,
};
use serde_json::{Value, json};

struct UndeclaredComment;

impl ResourceContract for UndeclaredComment {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "评论".to_owned()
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

struct DeclaredComment;

impl ResourceContract for DeclaredComment {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "已声明评论".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("body").label("内容"))
    }

    fn detail_fields() -> &'static [&'static str] {
        &["is_reply", "reply_count", "note"]
    }

    fn detail(record: &Value) -> Schema {
        UndeclaredComment::detail(record)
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
fn detail_projection_diagnosis_flags_undeclared_and_bool_fallback_without_leaking_values() {
    let record = json!({
        "id": 1,
        "body": "SENSITIVE_BODY_TEXT",
        "is_reply": true,
        "reply_count": 3,
        "note": null,
        "internal_secret": "TOP_SECRET_TOKEN"
    });

    // 未声明 detail_fields：is_reply 渲染为占位「未知」而非 false，且诊断明确指出漏声明与布尔回退风险。
    let projected = UndeclaredComment::record_value(&record);
    let html = crate::fly::strip_kx_anchors(
        &UndeclaredComment::detail(&projected).render_to_string(&ClosureCtx::empty()),
    );
    assert!(
        html.contains("<span class=\"kxed-infolist-placeholder\">未知</span>"),
        "{html}"
    );
    assert!(!html.contains("<span>false</span>"), "{html}");

    let report = diagnose_detail_projection::<UndeclaredComment>(&record);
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
            .any(|f| { f.name == "ghost_key" && f.status == DetailFieldStatus::MissingInRecord })
    );

    // 摘要只含字段名与状态，绝不泄露真实业务值。
    let summary = report.summary();
    assert!(
        summary.contains("is_reply: undeclared_dropped (bool_fallback_risk)"),
        "{summary}"
    );
    assert!(!summary.contains("SENSITIVE_BODY_TEXT"), "{summary}");
    assert!(!summary.contains("TOP_SECRET_TOKEN"), "{summary}");

    // 补齐 detail_fields 后：零漏声明，且明确区分 Present 与 NullValue。
    let clean = diagnose_detail_projection::<DeclaredComment>(&record);
    assert!(!clean.has_missing_declarations(), "{}", clean.summary());
    assert!(
        clean
            .fields
            .iter()
            .any(|f| { f.name == "is_reply" && f.status == DetailFieldStatus::Present })
    );
    assert!(
        clean
            .fields
            .iter()
            .any(|f| { f.name == "note" && f.status == DetailFieldStatus::NullValue })
    );
}
