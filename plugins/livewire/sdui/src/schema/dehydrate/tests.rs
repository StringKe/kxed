use super::*;
use crate::schema::{ElementKind, Field};
use crate::{HtmlDiv, RenderOperation, ToHtml, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn render_ctx<'a>(
    errors: &'a BTreeMap<String, Vec<String>>,
    state: &'a Value,
    viewer: &'a Viewer,
) -> ClosureCtx<'a> {
    ClosureCtx::for_render(errors, state, viewer, RenderOperation::Event, false)
}

fn text_field(name: &str) -> Field {
    Field::new(name.to_string(), ElementKind::TEXT_INPUT)
}

#[test]
fn the_declarative_pipeline_runs_before_the_author_closure() {
    let errors = BTreeMap::new();
    let state = json!({"code": "  ab-12  "});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut field = text_field("code");
    field.dehydrate.trim = true;
    field.dehydrate.strip_characters = vec!['-'];
    field.dehydrate.transform = Some(TextTransform::Uppercase);
    assert_eq!(
        field.dehydrated(state.get("code"), &ctx),
        Some(json!("AB12"))
    );

    field.dehydrate.state_using = Some(Closure::new(|ctx| {
        json!(format!("<{}>", ctx.state().unwrap_or_default()))
    }));
    assert_eq!(
        field.dehydrated(state.get("code"), &ctx),
        Some(json!("<AB12>"))
    );
}

#[test]
fn disabled_fields_stay_out_of_the_submission_surface() {
    let errors = BTreeMap::new();
    let state = json!({"plan": "enterprise"});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let mut field = text_field("plan");
    field.disabled = Closure::value(true);
    assert_eq!(field.dehydrated(state.get("plan"), &ctx), None);

    // 显式声明之后不再跟随 disabled，这是 Filament 的逃生口。
    field.dehydrate.saved = Some(Closure::value(true));
    assert_eq!(
        field.dehydrated(state.get("plan"), &ctx),
        Some(json!("enterprise"))
    );

    let mut excluded = text_field("plan");
    excluded.dehydrate.saved = Some(Closure::value(false));
    assert_eq!(excluded.dehydrated(state.get("plan"), &ctx), None);
}

#[test]
fn disabled_controls_carry_no_restore_marker() {
    let errors = BTreeMap::new();
    let state = json!({"plan": "enterprise"});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, true);

    let open = text_field("plan");
    let attributes = HtmlDiv::new()
        .with_attributes(open.prepare(&ctx).control_attributes())
        .to_html()
        .into_string();
    assert!(attributes.contains("data-livewire-restore=\"field:plan\""));

    let mut locked = text_field("plan");
    locked.disabled = Closure::value(true);
    let attributes = HtmlDiv::new()
        .with_attributes(locked.prepare(&ctx).control_attributes())
        .to_html()
        .into_string();
    assert!(
        !attributes.contains("data-livewire-restore"),
        "{attributes}"
    );
    assert!(attributes.contains(" disabled"), "{attributes}");
}

#[test]
fn the_batch_dehydrator_rewrites_fields_and_keeps_everything_else() {
    let store = json!({
        "name": "  Ada  ",
        "plan": "enterprise",
        "table": {"page": 2},
        "team": {"lead": " bob "}
    });

    let mut name = text_field("name");
    name.dehydrate.trim = true;
    let mut plan = text_field("plan");
    plan.disabled = Closure::value(true);
    let mut lead = text_field("team.lead");
    lead.dehydrate.trim = true;
    lead.dehydrate.transform = Some(TextTransform::Titlecase);

    let submitted = Dehydrator::new()
        .field(&name)
        .field(&plan)
        .field(&lead)
        .apply(&store);
    assert_eq!(
        submitted,
        json!({"name": "Ada", "table": {"page": 2}, "team": {"lead": "Bob"}})
    );
}
