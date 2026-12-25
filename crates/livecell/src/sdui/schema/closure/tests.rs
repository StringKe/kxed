use super::*;

#[test]
fn evaluates_static_text_and_ctx_functions() {
    let ctx = ClosureCtx::new("email", Some("a@b.c"));
    let static_text: Closure<String> = "Domain".into_closure();
    assert_eq!(static_text.get(&ctx), "Domain");
    let from_ctx: Closure<String> =
        (|ctx: &ClosureCtx| format!("{}:{}", ctx.name(), ctx.state().unwrap())).into_closure();
    assert_eq!(from_ctx.get(&ctx), "email:a@b.c");
    assert!(true.into_closure().get(&ctx));
    let hidden: Closure<bool> = { |_: &ClosureCtx| false }.into_closure();
    assert!(!hidden.get(&ctx));
}

#[test]
fn render_context_exposes_structured_state_identity_and_operation() {
    let errors = BTreeMap::new();
    let state = serde_json::json!({"status": "active", "address": {"city": "Dubai"}, "rows": [7]});
    let viewer = Viewer::authenticated("alice");
    let root = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Event, false);
    let ctx = root.for_field("name", Some("Alice"));

    assert_eq!(ctx.get("status").and_then(Value::as_str), Some("active"));
    assert_eq!(
        ctx.get("address.city").and_then(Value::as_str),
        Some("Dubai")
    );
    assert_eq!(ctx.get("rows.0").and_then(Value::as_u64), Some(7));
    assert_eq!(ctx.viewer().and_then(Viewer::subject), Some("alice"));
    assert_eq!(ctx.operation(), RenderOperation::Event);
    assert_eq!(ctx.state(), Some("Alice"));
}

#[test]
fn repeater_item_tags_with_record_fallback_registers_view() {
    use crate::sdui::fields::TagsInput;
    use crate::sdui::schema::Schema;
    use crate::sdui::store::rendered::{RenderedCollection, collect};

    let errors = BTreeMap::new();
    let empty_store = serde_json::json!({});
    let viewer = Viewer::anonymous();
    let record = serde_json::json!({"tags": ["prod", "edge"]});

    let mut ctx = ClosureCtx::for_render(
        &errors,
        &empty_store,
        &viewer,
        RenderOperation::Direct,
        false,
    )
    .with_record(&record)
    .with_record_fallback();
    ctx.scope = "members.0";

    assert_eq!(
        ctx.get("tags"),
        Some(&serde_json::json!(["prod", "edge"])),
        "ClosureCtx::get should fall back to record with relative name"
    );
    let schema = Schema::new().component(TagsInput::make("tags").tags(["fallback"]));
    let (_html, rendered) =
        collect(|| crate::sdui::render_to_string(|sink| schema.render(&ctx, sink)));
    assert!(
        matches!(
            rendered.get("members.0.tags"),
            Some(RenderedCollection::View)
        ),
        "expected RenderedCollection::View for record_fallback tags, got {:?}",
        rendered.get("members.0.tags")
    );
}
