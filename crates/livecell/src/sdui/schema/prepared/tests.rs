use crate::sdui::schema::{ClosureCtx, SchemaComponentExt};
use crate::sdui::{RenderOperation, TextInput, Viewer};
use serde_json::{json, Value};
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
        push_script, render_with_assets, CodeEditor, ColorPicker, Condition, DatePicker,
        DateTimePicker, RangePicker, Slider, TagsInput, TimePicker, TreeNode, TreeSelect,
        TreeState,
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
        LivecellRuntime, MountCtx, RenderCtx, RenderSink, Schema, SchemaRender,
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
            if self.form.apply(&event) {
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

        fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            ctx.render(Self::schema(), sink);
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
