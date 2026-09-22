use super::render_ctx;
use crate::layouts::{Step, Wizard};
use crate::schema::SchemaComponent;
use crate::{Schema, TextInput, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn onboarding() -> Wizard {
    Wizard::make("onboarding").steps([
        Step::make("Profile")
            .description("Who you are")
            .icon(crate::Html::text("1"))
            .field(&TextInput::make("title").required())
            .schema(Schema::new().component(TextInput::make("title").required())),
        Step::make("Team").schema(Schema::new().component(TextInput::make("role"))),
    ])
}

#[test]
fn wizard_emits_owned_step_calls_and_renders_the_active_schema() {
    let html = Wizard::make("onboarding")
        .steps([
            Step::make("Profile").schema(Schema::new().component(TextInput::make("title"))),
            Step::make("Team").schema(Schema::new().component(TextInput::make("role"))),
        ])
        .render()
        .into_string();
    assert!(html.contains("class=\"kxed-wizard\""));
    assert!(html.contains("data-livecell-click=\"$field.next\""));
    assert!(html.contains("name=\"title\""));
    assert!(!html.contains("name=\"role\""));
}

#[test]
fn step_chrome_carries_icon_description_and_the_current_step_marker() {
    let html = onboarding().render().into_string();
    assert!(html.contains("class=\"kxed-wizard-step-icon\""));
    assert!(html.contains("class=\"kxed-wizard-step-label\""));
    assert!(html.contains("<span class=\"kxed-wizard-step-description\">Who you are</span>"));
    assert!(html.contains("aria-current=\"step\""));
    assert!(html.contains("class=\"kxed-wizard-actions\""));
}

#[test]
fn a_failing_step_holds_the_wizard_back_and_only_reports_after_an_attempt() {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();

    let untouched = json!({});
    let idle = onboarding()
        .render_schema(&render_ctx(&errors, &untouched, &viewer))
        .into_string();
    assert!(idle.contains("data-livecell-click=\"$field.next\""));
    assert!(!idle.contains("class=\"kxed-wizard-errors\""));
    assert!(!idle.contains("不能为空"));
    assert!(idle.contains("name=\"title\""));

    let attempted = json!({"onboarding": 1});
    let blocked = onboarding()
        .render_schema(&render_ctx(&errors, &attempted, &viewer))
        .into_string();
    assert!(blocked.contains("class=\"kxed-wizard-errors\""));
    assert!(blocked.contains("不能为空"));
    assert!(blocked.contains("aria-describedby=\"onboarding-wizard-errors\""));
    assert!(blocked.contains("name=\"title\""));
    assert!(!blocked.contains("name=\"role\""));
    assert!(!blocked.contains("data-livecell-click=\"$field.prev\""));
}

#[test]
fn a_satisfied_step_lets_the_stored_target_step_through() {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"onboarding": 1, "title": "Ada"});
    let html = onboarding()
        .render_schema(&render_ctx(&errors, &state, &viewer))
        .into_string();
    assert!(html.contains("name=\"role\""));
    assert!(!html.contains("class=\"kxed-wizard-errors\""));
    assert!(html.contains("data-livecell-click=\"$field.prev\""));
}

#[test]
fn a_skippable_wizard_never_blocks_on_its_own_rules() {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"onboarding": 1});
    let html = onboarding()
        .skippable()
        .render_schema(&render_ctx(&errors, &state, &viewer))
        .into_string();
    assert!(html.contains("name=\"role\""));
    assert!(!html.contains("class=\"kxed-wizard-errors\""));
}
