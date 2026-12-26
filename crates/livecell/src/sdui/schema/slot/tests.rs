//! 统一 `SchemaSlot` 组合契约测试：八个字段槽、分区、折叠面板、抽屉、弹窗、表格与详情条目共用一套内容模型，
//! 且全部内容留在 `ClosureCtx` + `RenderSink` 内参与派生收集与资产收集。

use crate::sdui::{
    Action, ClosureCtx, Collapse, CollapsePanel, Dehydrator, Drawer, Infolist, Modal, PreEscaped,
    RenderOperation, Schema, SchemaComponentExt, SchemaSlot, Section, Table, TextEntry, TextInput,
    Validator, Viewer,
};
use serde_json::json;
use std::collections::BTreeMap;

fn check_pair() -> (&'static str, Action) {
    ("状态正常", Action::make("checkCode").label("检查"))
}

#[test]
fn same_slot_content_moves_across_field_and_container_slots_without_rewriting() {
    let errors = BTreeMap::new();
    let state = json!({"code": "SKU-1"});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);

    let cases = [
        TextInput::make("code")
            .after_label(check_pair())
            .render_schema_to_string(&ctx),
        TextInput::make("code")
            .after_content(check_pair())
            .render_schema_to_string(&ctx),
        TextInput::make("code")
            .below_content(check_pair())
            .render_schema_to_string(&ctx),
        Section::make("商品")
            .header_actions(check_pair())
            .render_schema_to_string(&ctx),
        Section::make("商品")
            .footer(check_pair())
            .render_schema_to_string(&ctx),
        Collapse::make("faq")
            .panel(CollapsePanel::make("p1", "详情").extra(check_pair()))
            .render_schema_to_string(&ctx),
        Drawer::make("preview")
            .heading("预览")
            .open(true)
            .footer(check_pair())
            .render_schema_to_string(&ctx),
        Table::static_rows("items", vec![json!({"id": 1})])
            .toolbar(check_pair())
            .render_schema_to_string(&ctx),
        Table::static_rows("items", vec![json!({"id": 1})])
            .header(check_pair())
            .render_schema_to_string(&ctx),
        Table::static_rows("items", vec![json!({"id": 1})])
            .footer(check_pair())
            .render_schema_to_string(&ctx),
        Infolist::make(state.clone())
            .entry(TextEntry::make("code").after_content(check_pair()))
            .render_schema_to_string(&ctx),
    ];

    for html in cases {
        assert!(html.contains("状态正常"), "{html}");
        assert!(html.contains("检查"), "{html}");
        assert!(html.contains("data-livecell-click=\"checkCode\""), "{html}");
    }

    // Modal::footer 在弹窗打开时完整渲染。
    let open_state = crate::sdui::actions::modal_testing::open_state(&["confirm"]);
    let modal_ctx = ClosureCtx::for_render(
        &errors,
        &open_state,
        &viewer,
        RenderOperation::Direct,
        false,
    );
    let modal_html = Action::make("confirm")
        .modal(Modal::make("确认").footer(check_pair()))
        .render_schema_to_string(&modal_ctx);
    assert!(modal_html.contains("状态正常"), "{modal_html}");
    assert!(modal_html.contains("checkCode"), "{modal_html}");
}

#[test]
fn plain_text_is_escaped_and_raw_html_is_explicit() {
    let ctx = ClosureCtx::empty();
    let escaped = TextInput::make("x")
        .after_label("<script>alert(1)</script>")
        .render_schema_to_string(&ctx);
    assert!(!escaped.contains("<script>"), "{escaped}");
    assert!(escaped.contains("&lt;script&gt;"), "{escaped}");

    let raw = TextInput::make("x")
        .after_label(PreEscaped("<span class=\"tag\">OK</span>".to_owned()))
        .render_schema_to_string(&ctx);
    assert!(raw.contains("<span class=\"tag\">OK</span>"), "{raw}");
}

#[test]
fn nested_fields_and_assets_inside_field_slots_participate_in_derivation() {
    let custom_script = crate::script!(remote: "https://example.test/slot-asset.js");
    let schema = Schema::new().component(
        TextInput::make("code").after_content((
            "附带子字段",
            TextInput::make("code_suffix")
                .required()
                .script(custom_script),
        )),
    );

    // 收集模式必须穿透字段插槽：field_names、Validator、Dehydrator 均能看到插槽内字段。
    assert_eq!(schema.field_names(), vec!["code", "code_suffix"]);
    assert_eq!(
        Validator::from_schema(schema.clone())
            .run(&json!({"code": "A", "code_suffix": ""}))
            .len(),
        1
    );
    assert_eq!(
        Dehydrator::from_schema(schema.clone())
            .apply(&json!({"code": "A", "code_suffix": "B", "extra": "drop"})),
        json!({"code": "A", "code_suffix": "B"})
    );

    // 资产收集保留插槽内脚本。
    let (_, assets) = schema.render_schema_with_assets(&ClosureCtx::empty());
    let (_, expected) = crate::sdui::render_with_assets(|sink| {
        crate::sdui::push_script(sink, custom_script);
    });
    assert!(assets.items().contains(&expected.items()[0]));
}

#[test]
fn closure_and_option_slots_skip_empty_wrappers() {
    let ctx = ClosureCtx::empty();
    let empty_html = TextInput::make("code")
        .after_label(|_ctx: &ClosureCtx<'_>| Option::<SchemaSlot>::None)
        .render_schema_to_string(&ctx);
    assert!(
        !empty_html.contains("kxed-slot-after-label"),
        "{empty_html}"
    );

    let dynamic = TextInput::make("code")
        .after_content(|c: &ClosureCtx<'_>| format!("字段:{}", c.name()))
        .render_schema_to_string(&ctx);
    assert!(dynamic.contains("字段:code"), "{dynamic}");
}
