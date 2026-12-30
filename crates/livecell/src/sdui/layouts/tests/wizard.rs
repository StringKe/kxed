use super::render_ctx;
use crate::sdui::layouts::{
    FlowStep, FlowSteps, Step, StepStatus, StepsVariant, Wizard, WizardPosition, observe_wizard,
};
use crate::sdui::schema::{SchemaComponentExt, Size};
use crate::sdui::{Schema, TextInput, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn onboarding() -> Wizard {
    Wizard::make("onboarding").steps([
        Step::make("Profile")
            .description("Who you are")
            .icon(crate::sdui::PreEscaped("1".to_owned()))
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
        .render_to_string();
    assert!(html.contains("class=\"kxed-wizard\""));
    assert!(html.contains("data-livecell-click=\"$field.next\""));
    assert!(html.contains("name=\"title\""));
    assert!(!html.contains("name=\"role\""));
}

#[test]
fn next_validates_the_visible_step_and_step_tabs_wait_for_the_server() {
    let html = onboarding().render_to_string();
    let next = html
        .split("<button")
        .find(|tag| tag.contains("data-livecell-click=\"$field.next\""))
        .expect("next button");
    assert!(next.contains("data-livecell-validate"), "{next}");
    let tabs: Vec<&str> = html
        .split("<button")
        .filter(|tag| tag.contains("role=\"tab\""))
        .collect();
    assert_eq!(tabs.len(), 2, "{html}");
    for tab in tabs {
        assert!(tab.contains("data-livecell-optimistic=\"false\""), "{tab}");
        assert!(!tab.contains("data-livecell-validate"), "{tab}");
    }
}

/// 前后按钮按 key 认节点，换步不会把焦点所在的「下一步」改成「上一步」；面板可由脚本聚焦。
#[test]
fn step_buttons_are_keyed_and_the_panel_is_focusable() {
    let html = onboarding().render_to_string();
    assert!(
        html.contains("data-livecell-key=\"wizard:onboarding:next\""),
        "{html}"
    );
    assert!(html.contains("role=\"tabpanel\" tabindex=\"-1\""), "{html}");
}

#[test]
fn flow_steps_are_read_only_and_mark_only_the_current_step() {
    let html = FlowSteps::make()
        .label("Order progress")
        .steps([
            FlowStep::make("Pending")
                .status(StepStatus::Finish)
                .at("2026-11-02T08:30:00Z"),
            FlowStep::make("Paid").status(StepStatus::Process),
            FlowStep::make("Shipped").description("Not yet"),
        ])
        .render_to_string();
    assert!(html.contains("role=\"list\"") && html.contains("aria-label=\"Order progress\""));
    assert_eq!(html.matches("role=\"listitem\"").count(), 3, "{html}");
    assert_eq!(html.matches("aria-current=\"step\"").count(), 1, "{html}");
    assert!(html.contains("kxed-wizard-step-finish") && html.contains("kxed-wizard-step-wait"));
    assert!(html.contains("datetime=\"2026-11-02T08:30:00Z\""), "{html}");
    assert!(
        html.contains("data-livecell-local-time=\"datetime\""),
        "{html}"
    );
    assert!(
        html.contains("title=\"2026-11-02 08:30:00 UTC+00:00\""),
        "{html}"
    );
    assert!(
        html.contains("<!--kx:t-->2026-11-02 08:30:00<!--/kx:t--></time>"),
        "{html}"
    );
    assert!(html.contains("<!--kx:t-->Not yet<!--/kx:t--></span>"));
    assert!(!html.contains("<button") && !html.contains("data-livecell-click"));
}

#[test]
fn step_chrome_carries_icon_description_and_the_current_step_marker() {
    let html = crate::sdui::strip_kx_anchors(&onboarding().render_to_string());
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
    let idle = onboarding().render_schema_to_string(&render_ctx(&errors, &untouched, &viewer));
    assert!(idle.contains("data-livecell-click=\"$field.next\""));
    assert!(!idle.contains("class=\"kxed-wizard-errors\""));
    assert!(!idle.contains("field is required</"));
    assert!(idle.contains("name=\"title\""));

    let attempted = json!({"onboarding": 1});
    let blocked = onboarding().render_schema_to_string(&render_ctx(&errors, &attempted, &viewer));
    assert!(blocked.contains("class=\"kxed-wizard-errors\""));
    assert!(blocked.contains("field is required"));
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
    let html = onboarding().render_schema_to_string(&render_ctx(&errors, &state, &viewer));
    assert!(html.contains("name=\"role\""));
    assert!(!html.contains("class=\"kxed-wizard-errors\""));
    let prev = html
        .split("<button")
        .find(|tag| tag.contains("data-livecell-click=\"$field.prev\""))
        .expect("prev button");
    assert!(prev.contains("data-kxed-await-upload"), "{prev}");
}

#[test]
fn a_submit_error_on_another_step_brings_that_step_up() {
    let viewer = Viewer::anonymous();
    let state = json!({"onboarding": 1, "title": "Ada"});
    let errors = BTreeMap::from([("title".to_owned(), vec!["Title is taken".to_owned()])]);
    let (html, position) = observe_wizard(|| {
        onboarding().render_schema_to_string(&render_ctx(&errors, &state, &viewer))
    });
    assert!(html.contains("name=\"title\""));
    assert!(html.contains("Title is taken"));
    assert!(!html.contains("name=\"role\""));
    assert_eq!(position, Some(WizardPosition { step: 0, last: 1 }));

    let own = BTreeMap::from([("role".to_owned(), vec!["Role is required".to_owned()])]);
    let (stays, position) =
        observe_wizard(|| onboarding().render_schema_to_string(&render_ctx(&own, &state, &viewer)));
    assert!(stays.contains("Role is required"));
    assert!(position.is_some_and(|position| position.is_last()));
}

#[test]
fn a_skippable_wizard_never_blocks_on_its_own_rules() {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"onboarding": 1});
    let html = onboarding()
        .skippable()
        .render_schema_to_string(&render_ctx(&errors, &state, &viewer));
    assert!(html.contains("name=\"role\""));
    assert!(!html.contains("class=\"kxed-wizard-errors\""));
}

fn step_classes(html: &str) -> Vec<&str> {
    html.split("class=\"kxed-wizard-step kxed-wizard-step-")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap_or_default())
        .collect()
}

#[test]
fn step_status_follows_progress_and_marks_a_blocked_step_as_error() {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let three = || onboarding().steps([Step::make("Done")]);

    let passed = json!({"onboarding": 1, "title": "Ada"});
    let html = three().render_schema_to_string(&render_ctx(&errors, &passed, &viewer));
    assert_eq!(step_classes(&html), vec!["finish", "process", "wait"]);
    assert!(html.contains("<span class=\"kxed-sr-only\"><!--kx:t-->Completed<!--/kx:t--></span>"));
    assert!(
        html.contains("<span class=\"kxed-sr-only\"><!--kx:t-->In progress<!--/kx:t--></span>")
    );
    assert!(html.contains("<span class=\"kxed-sr-only\"><!--kx:t-->Waiting<!--/kx:t--></span>"));

    let blocked = json!({"onboarding": 2});
    let html = three()
        .status_label(StepStatus::Error, "Needs attention")
        .render_schema_to_string(&render_ctx(&errors, &blocked, &viewer));
    assert_eq!(step_classes(&html), vec!["error", "wait", "wait"]);
    assert!(
        html.contains("<span class=\"kxed-sr-only\"><!--kx:t-->Needs attention<!--/kx:t--></span>")
    );
}

#[test]
fn an_explicit_step_status_overrides_progress() {
    let html = Wizard::make("import")
        .steps([
            Step::make("Upload").status(StepStatus::Finish),
            Step::make("Parse").status(|_: &crate::sdui::ClosureCtx<'_>| StepStatus::Error),
        ])
        .render_to_string();
    assert_eq!(step_classes(&html), vec!["finish", "error"]);
}

#[test]
fn steps_number_themselves_and_expose_layout_variants() {
    let plain = crate::sdui::strip_kx_anchors(
        &Wizard::make("setup")
            .steps([Step::make("One"), Step::make("Two")])
            .render_to_string(),
    );
    assert!(plain.contains("<span class=\"kxed-wizard-step-icon\" aria-hidden=\"true\">2</span>"));
    assert!(!plain.contains("aria-orientation"));

    let styled = Wizard::make("setup")
        .vertical()
        .size(Size::Xs)
        .variant(StepsVariant::Dot)
        .steps([Step::make("One").icon(crate::sdui::PreEscaped("*".to_owned()))])
        .render_to_string();
    assert!(styled.contains("class=\"kxed-wizard kxed-wizard-vertical kxed-wizard-dot\""));
    assert!(styled.contains("data-kxed-size=\"xs\""), "{styled}");
    let root = &styled[..styled.find('>').expect("wizard root tag")];
    assert!(
        !root.contains("data-kxed-size"),
        "panels keep their control sizes: {root}"
    );
    assert!(styled.contains("aria-orientation=\"vertical\""));
    assert!(styled.contains("<span class=\"kxed-wizard-step-dot\" aria-hidden=\"true\"></span>"));
    assert!(!styled.contains("kxed-wizard-step-icon"));

    let nav = Wizard::make("setup")
        .variant(StepsVariant::Navigation)
        .size(Size::Sm)
        .steps([Step::make("One")])
        .render_to_string();
    assert!(nav.contains("class=\"kxed-wizard kxed-wizard-navigation\""));
    assert!(nav.contains("data-kxed-size=\"sm\""), "{nav}");
    assert!(!plain.contains("data-kxed-size"), "{plain}");
}

#[test]
fn wizard_omits_empty_actions_sets_surface_and_supports_visibility_and_step_columns() {
    let single = Wizard::make("solo")
        .surface(crate::sdui::Surface::Plain)
        .visible_when(crate::sdui::Condition::field("show_wizard").checked())
        .steps([
            Step::make("Only")
                .columns(2u8)
                .visible_when(crate::sdui::Condition::field("show_step").checked())
                .schema(Schema::new().component(TextInput::make("name").required())),
            Step::make("HiddenStep").hidden(),
        ]);
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"show_wizard": false, "show_step": false});
    let html = crate::sdui::strip_kx_anchors(
        &single.render_schema_to_string(&render_ctx(&errors, &state, &viewer)),
    );
    assert!(html.contains("data-kxed-surface=\"plain\""), "{html}");
    assert!(!html.contains("kxed-wizard-actions"), "{html}");
    assert!(!html.contains("HiddenStep"), "{html}");
    assert!(html.contains("kxed-wizard-panel kxed-grid"), "{html}");
    assert!(html.contains("--kxed-cols:2"), "{html}");
    assert!(html.contains("x-show=\""), "{html}");
    assert!(html.contains("display:none"), "{html}");
    assert_eq!(Wizard::make("off").hidden().render_to_string(), "");
    let schema = Schema::new().component(single);
    assert!(
        crate::sdui::Validator::from_schema(schema)
            .run(&json!({"show_wizard": true, "show_step": false, "name": ""}))
            .is_empty()
    );
}
