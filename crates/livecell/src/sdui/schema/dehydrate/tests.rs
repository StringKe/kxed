use super::*;
use crate::sdui::layouts::{Step, Wizard};
use crate::sdui::schema::{AsField, ElementKind, Field, Schema};
use crate::sdui::{RenderOperation, RichText, TextInput, Viewer};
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

    let normalised = || {
        TextInput::make("code")
            .trim()
            .strip_characters(['-'])
            .transform(TextTransform::Uppercase)
    };
    assert_eq!(
        normalised().as_field().dehydrated(state.get("code"), &ctx),
        Some(json!("AB12"))
    );
    assert_eq!(
        normalised()
            .as_field()
            .dehydrated(Some(&json!("  ship-it  ")), &ctx),
        Some(json!("SHIPIT"))
    );

    let authored = normalised().dehydrate_state_using(Closure::new(|ctx| {
        json!(format!("<{}>", ctx.state().unwrap_or_default()))
    }));
    assert_eq!(
        authored.as_field().dehydrated(state.get("code"), &ctx),
        Some(json!("<AB12>"))
    );
}

/// Trix 的提交值来自浏览器：进提交面前先按白名单清洗，作者闭包读到的也是清洗后的文本。
#[test]
fn rich_text_submissions_are_sanitized_before_the_author_closure() {
    let errors = BTreeMap::new();
    let raw = "<div class=\"x\">hi<script>alert(1)</script><a href=\"javascript:x\">a</a></div>";
    let state = json!({ "note": raw });
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);
    let cleaned = "<div>hi<a rel=\"noopener noreferrer nofollow\">a</a></div>";

    let submitted = RichText::make("note")
        .as_field()
        .dehydrated(state.get("note"), &ctx);
    assert_eq!(submitted, Some(json!(cleaned)));

    let authored = RichText::make("note").dehydrate_state_using(Closure::new(|ctx| {
        json!(format!("[{}]", ctx.state().unwrap_or_default()))
    }));
    assert_eq!(
        authored.as_field().dehydrated(state.get("note"), &ctx),
        Some(json!(format!("[{cleaned}]")))
    );

    let plain = TextInput::make("note")
        .as_field()
        .dehydrated(state.get("note"), &ctx);
    assert_eq!(plain, Some(json!(raw)));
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

    // 显式声明之后不再跟随 disabled。
    field.dehydrate.saved = Some(Closure::value(true));
    assert_eq!(
        field.dehydrated(state.get("plan"), &ctx),
        Some(json!("enterprise"))
    );

    let mut excluded = text_field("plan");
    excluded.dehydrate.saved = Some(Closure::value(false));
    assert_eq!(excluded.dehydrated(state.get("plan"), &ctx), None);
}

/// readonly 与 disabled 一样只是浏览器属性：篡改后写进 store 的值默认不进提交面。
#[test]
fn readonly_fields_stay_out_of_the_submission_surface() {
    let errors = BTreeMap::new();
    let state = json!({"price": "0.01"});
    let viewer = Viewer::anonymous();
    let ctx = render_ctx(&errors, &state, &viewer);

    let locked = TextInput::make("price").readonly();
    assert_eq!(locked.as_field().dehydrated(state.get("price"), &ctx), None);
    let conditional =
        TextInput::make("price").readonly_if(|ctx: &ClosureCtx<'_>| ctx.get("price").is_some());
    assert_eq!(
        conditional.as_field().dehydrated(state.get("price"), &ctx),
        None
    );
    let opted_in = TextInput::make("price").readonly().saved(true);
    assert_eq!(
        opted_in.as_field().dehydrated(state.get("price"), &ctx),
        Some(json!("0.01"))
    );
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

/// 浏览器能写任意 `field:` 路径；从 schema 派生的提交面只放行表单里留在提交面上的字段。
#[test]
fn the_schema_dehydrator_keeps_only_submitted_form_fields() {
    let form = Schema::new()
        .component(TextInput::make("name").trim())
        .component(TextInput::make("plan").disabled())
        .component(TextInput::make("owner").readonly())
        .component(TextInput::make("secret").visible(false))
        .component(Wizard::make("flow").steps([
            Step::make("One").schema(Schema::new().component(TextInput::make("first"))),
            Step::make("Two").schema(Schema::new().component(TextInput::make("second"))),
        ]));
    let store = json!({
        "name": "  Ada  ",
        "plan": "enterprise",
        "owner": "mallory",
        "secret": "x",
        "role": "admin",
        "$table": {"page": 2},
        "flow": 0,
        "second": "later"
    });
    let submitted = Dehydrator::from_schema(form.clone()).apply(&store);
    assert_eq!(submitted, json!({"name": "Ada", "second": "later"}));

    let without = Dehydrator::from_schema(form)
        .without("second")
        .apply(&store);
    assert_eq!(without, json!({"name": "Ada"}));
}
