use super::derived::{field_errors, runtime_for};
use super::support::Drafts;
use crate::sdui::actions::Action;
use crate::sdui::fields::{Radio, RadioOption, Select, SelectOption};
use crate::sdui::layouts::Section;
use crate::sdui::schema::{ClosureCtx, Dehydrator, Schema, Validator};
use crate::sdui::{Modal, RenderOperation, TextInput, Viewer, modal_field};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// 审阅项 1：`fill_from_record` 弹窗里取值顺序必须是 store -> record -> 初始值。
/// 分别覆盖：记录非空、记录为 null、store 已改写、store 已清空，全部同时断言渲染与提交。
#[tokio::test]
async fn fill_from_record_modal_prefers_record_value_over_declared_default() {
    const RETAG: &str = "$resource.action.retag";
    let kind_path = modal_field(&format!("{RETAG}:1"), "kind");

    // 1) 记录值非空（second）：渲染显示 Second，提交保持 second，不被初始值 first 覆盖。
    let drafts = Drafts::seed();
    drafts.data().rows[0]["kind"] = json!("second");
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();
    let html = super::modals::open_all(&mut page, "retag").await;
    let label_slice = html
        .split(&format!(r#"data-livecell-selected-label="{kind_path}""#))
        .nth(1)
        .and_then(|rest| rest.split("</span>").next())
        .expect("retag kind selected label");
    assert!(
        label_slice.contains("Second") && !label_slice.contains("First"),
        "expected Second displayed from record, got: {label_slice}"
    );
    let reply = page.call(RETAG, [json!("1")]).await.unwrap();
    assert_eq!(field_errors(reply), Vec::<String>::new());
    assert_eq!(drafts.data().actions, [json!({"kind": "second"})]);

    // 2) 记录值为 null：渲染回退初始值 First，提交也收到 first。
    let drafts = Drafts::seed();
    drafts.data().rows[0]["kind"] = Value::Null;
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();
    let html = super::modals::open_all(&mut page, "retag").await;
    let label_slice = html
        .split(&format!(r#"data-livecell-selected-label="{kind_path}""#))
        .nth(1)
        .and_then(|rest| rest.split("</span>").next())
        .expect("retag kind selected label");
    assert!(
        label_slice.contains("First"),
        "expected First displayed when record value is null, got: {label_slice}"
    );
    let reply = page.call(RETAG, [json!("1")]).await.unwrap();
    assert_eq!(field_errors(reply), Vec::<String>::new());
    assert_eq!(drafts.data().actions, [json!({"kind": "first"})]);

    // 3) store 已改写（记录 second，用户改选 first）：渲染显示 First，提交 first。
    let drafts = Drafts::seed();
    drafts.data().rows[0]["kind"] = json!("second");
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();
    super::modals::open_all(&mut page, "retag").await;
    page.set(format!("field:{kind_path}"), "first")
        .sync()
        .await
        .unwrap();
    let html = page.html().to_owned();
    let label_slice = html
        .split(&format!(r#"data-livecell-selected-label="{kind_path}""#))
        .nth(1)
        .and_then(|rest| rest.split("</span>").next())
        .expect("retag kind selected label");
    assert!(
        label_slice.contains("First"),
        "expected First after user edit, got: {label_slice}"
    );
    let reply = page.call(RETAG, [json!("1")]).await.unwrap();
    assert_eq!(field_errors(reply), Vec::<String>::new());
    assert_eq!(drafts.data().actions, [json!({"kind": "first"})]);

    // 4) store 已清空（记录 second，用户清空写空串）：渲染不显示 First/Second，提交空串。
    let drafts = Drafts::seed();
    drafts.data().rows[0]["kind"] = json!("second");
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();
    super::modals::open_all(&mut page, "retag").await;
    page.set(format!("field:{kind_path}"), "")
        .sync()
        .await
        .unwrap();
    let html = page.html().to_owned();
    let label_slice = html
        .split(&format!(r#"data-livecell-selected-label="{kind_path}""#))
        .nth(1)
        .and_then(|rest| rest.split("</span>").next())
        .expect("retag kind selected label");
    assert!(
        !label_slice.contains("First") && !label_slice.contains("Second"),
        "expected cleared select not to show First or Second, got: {label_slice}"
    );
    let reply = page.call(RETAG, [json!("1")]).await.unwrap();
    assert_eq!(field_errors(reply), Vec::<String>::new());
    assert_eq!(drafts.data().actions, [json!({"kind": ""})]);
}

/// 审阅项 2：页面字段带初始值时，同一 Schema 内未换过记录根的 `fill_from_record` 弹窗不能把页面 store 当成行记录。
#[test]
fn page_field_default_does_not_leak_into_same_schema_fill_from_record_modal() {
    let schema = Schema::new()
        .component(TextInput::make("title").value("Page Default"))
        .component(
            Action::make("Edit").action("edit_modal").modal(
                Modal::make("Edit")
                    .fill_from_record()
                    .schema([TextInput::make("title")]),
            ),
        );
    let state = json!({
        "$ui:modal:edit_modal": true
    });
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = schema.render_to_string(&ctx);
    let modal_title = modal_field("edit_modal", "title");
    assert!(
        html.contains(&format!(r#"data-livecell-field="{modal_title}""#)),
        "modal should be open and render its title field"
    );
    let modal_section = html
        .split(&format!(r#"data-livecell-field="{modal_title}""#))
        .nth(1)
        .expect("modal title field");
    assert!(
        !modal_section.contains(r#"value="Page Default""#),
        "modal fill_from_record must not read page field default as row_record: {modal_section}"
    );
}

/// 审阅项 3：多轮嵌套条件分区内的声明初始值在渲染、校验、提交三处一致生效。
#[test]
fn nested_conditional_sections_resolve_multi_round_declared_defaults() {
    let schema = Schema::new()
        .component(
            Select::make("kind")
                .value("first")
                .options([
                    SelectOption::new("first", "First"),
                    SelectOption::new("second", "Second"),
                ])
                .required(),
        )
        .component(
            Section::make("Layer 1")
                .visible(|ctx: &ClosureCtx<'_>| {
                    ctx.get("kind").and_then(Value::as_str) == Some("first")
                })
                .schema([Radio::make("mode")
                    .value("fast")
                    .options([
                        RadioOption::new("fast", "Fast"),
                        RadioOption::new("slow", "Slow"),
                    ])
                    .required()])
                .child(
                    Section::make("Layer 2")
                        .visible(|ctx: &ClosureCtx<'_>| {
                            ctx.get("mode").and_then(Value::as_str) == Some("fast")
                        })
                        .schema([TextInput::make("extra").value("deep").required()]),
                ),
        );

    let state = json!({});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = schema.render_to_string(&ctx);
    assert!(html.contains(r#"data-livecell-field="mode""#), "{html}");
    assert!(html.contains(r#"data-livecell-field="extra""#), "{html}");
    assert!(html.contains(r#"value="deep""#), "{html}");

    let validator = Validator::from_schema(schema.clone());
    let dehydrator = Dehydrator::from_schema(schema);
    assert_eq!(validator.run(&state), BTreeMap::new());
    assert_eq!(
        dehydrator.apply(&state),
        json!({
            "kind": "first",
            "mode": "fast",
            "extra": "deep",
        })
    );
}

/// 审阅项 4：显式 `.field(..)` 覆盖派生字段时保留被替换派生条目的声明初始值。
#[test]
fn explicit_field_override_preserves_derived_default() {
    let schema = Schema::new().component(Select::make("kind").value("first").options([
        SelectOption::new("first", "First"),
        SelectOption::new("second", "Second"),
    ]));
    let override_field = Select::make("kind").required();
    let validator = Validator::from_schema(schema.clone()).field(&override_field);
    let dehydrator = Dehydrator::from_schema(schema).field(&override_field);

    assert_eq!(validator.run(&json!({})), BTreeMap::new());
    assert_eq!(dehydrator.apply(&json!({})), json!({"kind": "first"}));
}

/// 第三轮审阅项 2：`for_record` 换根后重置 `defaults_merged`，嵌套在已有外层补值的 Schema 中的按记录子表单仍能补齐初始值并驱动联动。
#[test]
fn for_record_resets_defaults_merged_for_nested_record_form() {
    use crate::sdui::RenderSink;
    use crate::sdui::schema::SchemaComponent;

    struct RecordFormBlock {
        record: Value,
        inner: Schema,
    }

    impl SchemaComponent for RecordFormBlock {
        fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
            let record_ctx = ctx.for_record(&self.record);
            self.inner.render(&record_ctx, sink);
        }
    }

    let inner = Schema::new()
        .component(Select::make("kind").value("first").options([
            SelectOption::new("first", "First"),
            SelectOption::new("second", "Second"),
        ]))
        .component(
            TextInput::make("detail")
                .visible(|ctx: &ClosureCtx<'_>| {
                    ctx.get("kind").and_then(Value::as_str) == Some("first")
                })
                .required(),
        );
    let outer = Schema::new()
        .component(TextInput::make("outer_title").value("Outer"))
        .component(RecordFormBlock {
            record: json!({"id": 1}),
            inner,
        });

    let state = json!({});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = outer.render_to_string(&ctx);
    assert!(
        html.contains(r#"data-livecell-field="detail""#),
        "expected detail field visible inside for_record sub-schema: {html}"
    );
}
