use crate::sdui::schema::{ClosureCtx, SchemaComponentExt};
use crate::sdui::{RenderOperation, TextInput, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render(input: &TextInput, errors: &BTreeMap<String, Vec<String>>, state: &Value) -> String {
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(errors, state, &viewer, RenderOperation::Direct, false);
    input.render_schema_to_string(&ctx)
}

fn error_element(html: &str) -> &str {
    let start = html
        .find("<p ")
        .filter(|_| html.contains("data-livecell-error-for"))
        .expect("error element");
    let tail = &html[start..];
    &tail[..tail.find("</p>").expect("closing tag")]
}

#[test]
fn the_error_slot_is_always_rendered_and_hidden_until_there_is_an_error() {
    let input = TextInput::make("title").label("Title");
    let quiet = render(&input, &BTreeMap::new(), &json!({}));
    let slot = error_element(&quiet);
    assert!(slot.contains("data-livecell-error-for=\"title\""), "{slot}");
    assert!(slot.contains("id=\"title-error\""), "{slot}");
    assert!(slot.contains(" hidden"), "{slot}");
    assert!(!quiet.contains("aria-invalid"), "{quiet}");

    let errors = BTreeMap::from([("title".to_string(), vec!["Too short".to_string()])]);
    let failed = render(&input, &errors, &json!({}));
    let slot = error_element(&failed);
    assert!(slot.contains("Too short"), "{slot}");
    assert!(!slot.contains(" hidden"), "{slot}");
    assert!(failed.contains("aria-invalid=\"true\""), "{failed}");
}

#[test]
fn hidden_controls_keep_write_locks_and_only_emit_assets_when_present_in_the_dom() {
    use crate::sdui::bundles::{FORM_WIDGETS_SCRIPT as FORM, SDUI_COMPONENTS_SCRIPT as COMPONENTS};
    use crate::sdui::{
        CodeEditor, ColorPicker, Condition, DatePicker, DateTimePicker, RangePicker, Slider,
        TagsInput, TimePicker, TreeNode, TreeSelect, TreeState, push_script, render_with_assets,
    };
    use crate::store::rendered::{self, RenderedCollection};

    let ctx = ClosureCtx::empty();
    macro_rules! check {
        ($field:expr, $scripts:expr) => {{
            let ((html, assets), paths) = rendered::collect(|| {
                $field.hidden().render_schema_with_assets(&ctx)
            });
            assert!(html.is_empty(), "{html}");
            assert!(assets.is_empty(), "{assets:?}");
            assert!(matches!(
                paths.get(rendered::LOCKED_KEY),
                Some(RenderedCollection::Locked(locked)) if locked.contains("choice")
            ));

            let (_, expected) = $field.render_schema_with_assets(&ctx);
            let (html, assets) = $field
                .visible_when(Condition::field("mode").eq("enabled"))
                .render_schema_with_assets(&ctx);
            assert!(html.contains("x-show=") && html.contains("display:none"), "{html}");
            assert_eq!(assets, expected);
            for script in $scripts {
                let (_, reference) = render_with_assets(|sink| push_script(sink, script));
                assert!(assets.items().contains(&reference.items()[0]), "{assets:?}");
            }
        }};
    }

    let tree = TreeState::new("regions", [TreeNode::new("cn", "China").leaf()]);
    check!(TreeSelect::make("choice", &tree), [COMPONENTS, FORM]);
    check!(Slider::make("choice"), [FORM]);
    check!(CodeEditor::make("choice"), [COMPONENTS]);
    check!(
        TagsInput::make("choice").tags(["a"]).split_keys(["Enter"]),
        [FORM]
    );
    check!(ColorPicker::make("choice"), [COMPONENTS, FORM]);
    check!(RangePicker::make("choice"), [COMPONENTS, FORM]);
    check!(DatePicker::make("choice"), [COMPONENTS, FORM]);
    check!(DateTimePicker::make("choice"), [COMPONENTS, FORM]);
    check!(TimePicker::make("choice"), [COMPONENTS, FORM]);
}

#[tokio::test]
async fn hidden_and_invisible_fields_drop_client_writes_while_preserving_server_values() {
    use crate::sdui::{
        ComponentEvent, Dehydrator, EventCtx, FormState, Hidden, LiveComponent, LiveResult,
        LivecellRuntime, MountCtx, RenderCtx, Schema, SchemaRender,
    };
    use std::sync::{Arc, Mutex};

    struct Probe {
        form: FormState,
        submitted: Arc<Mutex<Vec<Value>>>,
    }

    impl Probe {
        fn schema() -> Schema {
            Schema::new()
                .component(Hidden::make("sku_id"))
                .component(TextInput::make("title"))
                .component(TextInput::make("internal").visible(false))
        }
    }

    impl LiveComponent for Probe {
        async fn mount(&mut self, _: &mut MountCtx<'_>) -> LiveResult {
            self.form
                .fill(json!({"sku_id": "sku-7", "title": "Lamp", "internal": "keep"}));
            Ok(())
        }

        async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
            if self.form.apply(&event, ctx.fields()) {
                return Ok(());
            }
            let validator = crate::sdui::Validator::from_schema(Self::schema());
            let dehydrator = Dehydrator::from_schema(Self::schema());
            if let Some(data) = self.form.submit(&validator, &dehydrator, ctx) {
                self.submitted.lock().unwrap().push(data);
            }
            Ok(())
        }

        fn schema_state(&self) -> Value {
            self.form.state()
        }

        fn render(&self, ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            ctx.render(Self::schema())
        }
    }

    let submitted = Arc::new(Mutex::new(Vec::new()));
    let sink = submitted.clone();
    let runtime = LivecellRuntime::default();
    runtime
        .page("/probe", move || Probe {
            form: FormState::new(),
            submitted: sink.clone(),
        })
        .unwrap();
    let mut page = runtime.test("/probe", Viewer::anonymous()).await.unwrap();
    page.set("field:sku_id", "sku-999")
        .set("field:internal", "tampered")
        .set("field:title", "Desk Lamp")
        .call("save", [])
        .await
        .unwrap();
    assert_eq!(
        submitted.lock().unwrap().as_slice(),
        [json!({"sku_id": "sku-7", "title": "Desk Lamp"})]
    );
}

#[test]
fn closure_ctx_hiding_child_labels_turns_explicit_labels_sr_only() {
    let base = ClosureCtx::empty();
    assert!(!base.hides_child_labels());
    let hidden_ctx = base.hiding_child_labels();
    assert!(hidden_ctx.hides_child_labels());

    let field = TextInput::make("title").label("标题");
    let visible_html = field.render_schema_to_string(&base);
    assert!(
        visible_html.contains("class=\"kxed-label\""),
        "{visible_html}"
    );
    assert!(!visible_html.contains("kxed-sr-only"), "{visible_html}");

    let hidden_html = field.render_schema_to_string(&hidden_ctx);
    assert!(
        hidden_html.contains("class=\"kxed-label kxed-sr-only\""),
        "{hidden_html}"
    );
    assert!(hidden_html.contains("标题"), "{hidden_html}");
}

#[test]
fn field_header_always_wraps_trailing_actions_and_groups_label_slots() {
    let ctx = ClosureCtx::empty();

    // hidden_label + 仅 hint：trailing 包进 .kxed-field-header-actions 以保持右对齐
    let hidden_hint = TextInput::make("title")
        .label("标题")
        .hidden_label()
        .hint("可选")
        .render_schema_to_string(&ctx);
    assert!(
        hidden_hint.contains("class=\"kxed-field-header\"")
            && hidden_hint.contains("class=\"kxed-field-header-actions\"")
            && hidden_hint.contains("class=\"kxed-hint\""),
        "{hidden_hint}"
    );

    // label("") + 仅 hint：无 <label>，trailing 仍包进 .kxed-field-header-actions
    let empty_label_hint = TextInput::make("title")
        .label("")
        .hint("最多 40 字")
        .render_schema_to_string(&ctx);
    assert!(!empty_label_hint.contains("<label"), "{empty_label_hint}");
    assert!(
        empty_label_hint.contains("class=\"kxed-field-header\"")
            && empty_label_hint.contains("class=\"kxed-field-header-actions\"")
            && empty_label_hint.contains("最多 40 字"),
        "{empty_label_hint}"
    );

    // before_label / after_label 与 hint 共存时，label 槽位归入 .kxed-field-label-row
    let with_slots_and_hint = TextInput::make("title")
        .label("标题")
        .before_label("前")
        .after_label("后")
        .hint("提示")
        .render_schema_to_string(&ctx);
    let header_pos = with_slots_and_hint
        .find("class=\"kxed-field-header\"")
        .expect("header");
    let row_pos = with_slots_and_hint
        .find("class=\"kxed-field-label-row\"")
        .expect("label row");
    let actions_pos = with_slots_and_hint
        .find("class=\"kxed-field-header-actions\"")
        .expect("header actions");
    assert!(
        header_pos < row_pos && row_pos < actions_pos,
        "{with_slots_and_hint}"
    );
}

#[test]
fn boolean_fields_render_hint_after_label_and_tooltip() {
    use crate::sdui::{Checkbox, Chip, Toggle};

    let checkbox_html = Checkbox::make("agree")
        .label("同意协议")
        .hint("必选")
        .render_to_string();
    let label_pos = checkbox_html.find("同意协议").expect("label");
    let hint_pos = checkbox_html.find("class=\"kxed-hint\"").expect("hint");
    assert!(label_pos < hint_pos, "{checkbox_html}");
    assert!(checkbox_html.contains("必选"), "{checkbox_html}");

    let toggle_html = Toggle::make("enabled")
        .label("启用")
        .tooltip("说明文案")
        .hint("立即生效")
        .render_to_string();
    let tooltip_pos = toggle_html.find("kxed-field-title").expect("title");
    let toggle_hint_pos = toggle_html.find("class=\"kxed-hint\"").expect("hint");
    assert!(tooltip_pos < toggle_hint_pos, "{toggle_html}");
    assert!(toggle_html.contains("立即生效"), "{toggle_html}");

    let chip_html = Chip::make("vip")
        .label("VIP")
        .hint("专属")
        .render_to_string();
    assert!(
        chip_html.contains("class=\"kxed-hint\"") && chip_html.contains("专属"),
        "{chip_html}"
    );
}

#[test]
fn inline_label_adds_modifier_class_independent_of_inline() {
    let on = TextInput::make("motto")
        .label("Motto")
        .inline_label()
        .render_to_string();
    assert!(on.contains("kxed-field-inline-label"), "{on}");
    assert!(!on.contains("kxed-field-inline "), "{on}");

    let off = TextInput::make("motto")
        .label("Motto")
        .inline_label_if(|_: &ClosureCtx| false)
        .render_to_string();
    assert!(!off.contains("kxed-field-inline-label"), "{off}");
}

#[test]
fn placeholder_and_hidden_implement_as_field_and_shell_builders() {
    use crate::sdui::{AsField, Dehydrator, Hidden, Placeholder, Validator};

    let placeholder = Placeholder::make("summary")
        .label("汇总")
        .hidden_label()
        .inline_label()
        .before_label("前")
        .after_label("后")
        .content("展示内容");
    assert_eq!(
        placeholder.as_field().name.get(&ClosureCtx::empty()),
        "summary"
    );
    let html = placeholder.render_to_string();
    assert!(html.contains("kxed-sr-only"), "{html}");
    assert!(html.contains("kxed-field-inline-label"), "{html}");
    assert!(html.contains("kxed-field-label-row"), "{html}");
    assert!(html.contains("kxed-slot-before-label"), "{html}");
    assert!(html.contains("kxed-slot-after-label"), "{html}");

    let hidden = Hidden::make("token").value("secret");
    assert_eq!(hidden.as_field().name.get(&ClosureCtx::empty()), "token");
    assert!(
        Validator::new()
            .field(&hidden)
            .run(&json!({"token": "abc"}))
            .is_empty()
    );
    let dehydrated = Dehydrator::new()
        .field(&hidden)
        .apply(&json!({"token": "abc"}));
    assert_eq!(dehydrated["token"], json!("abc"));

    let disabled_hidden = Hidden::make("token").disabled();
    let stripped = Dehydrator::new()
        .field(&disabled_hidden)
        .apply(&json!({"token": "abc"}));
    assert!(stripped.get("token").is_none(), "{stripped}");
}
