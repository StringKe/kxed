use super::{Chip, ChipGroup, ChipOption};
use crate::sdui::fields::tests::error_row;
use crate::sdui::schema::{ClosureCtx, Validator};
use crate::sdui::{RenderOperation, Rule, SchemaComponentExt, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render_chip(field: &Chip, state: Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    field.render_schema_to_string(&ctx)
}

fn render_group(field: &ChipGroup, state: Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    field.render_schema_to_string(&ctx)
}

fn input_tag<'a>(html: &'a str, value: &str) -> &'a str {
    let at = html
        .find(&format!("value=\"{value}\""))
        .expect("option renders");
    let start = html[..at].rfind("<input").expect("input opens");
    let end = at + html[at..].find('>').expect("input closes");
    &html[start..=end]
}

#[test]
fn chip_renders_a_single_pill_shaped_checkbox_with_its_field_label() {
    let html = render_chip(&Chip::make("agree").label("Accept terms"), json!({}));
    assert!(html.contains("kxed-chip-single"), "{html}");
    assert!(html.contains("type=\"checkbox\""), "{html}");
    assert!(html.contains("Accept terms"), "{html}");
    assert!(!html.contains(" checked"), "{html}");
}

#[test]
fn chip_helper_and_error_render_outside_the_pill_label() {
    let field = Chip::make("agree")
        .label("Accept terms")
        .helper_text("Read them first")
        .error("Must accept");
    let html = render_chip(&field, json!({}));
    let start = html.find("<label").expect("pill label opens");
    let end = start + html[start..].find("</label>").expect("pill label closes");
    let pill = &html[start..end];
    assert!(pill.contains("Accept terms"), "{html}");
    assert!(!pill.contains("Read them first"), "{html}");
    assert!(!pill.contains("Must accept"), "{html}");
    assert!(html[end..].contains("Read them first"), "{html}");
    assert!(html[end..].contains("Must accept"), "{html}");
    assert!(!error_row(&html, "agree").contains(" hidden"), "{html}");
}

#[test]
fn chip_stored_value_wins_over_the_declared_default() {
    let field = Chip::make("agree").checked(false);
    let stored = render_chip(&field, json!({"agree": true}));
    assert!(stored.contains(" checked"), "{stored}");
    let declared = render_chip(&field, json!({}));
    assert!(!declared.contains(" checked"), "{declared}");
}

#[test]
fn chip_disabled_carries_the_attribute() {
    let html = render_chip(&Chip::make("agree").disabled(), json!({}));
    assert!(html.contains(" disabled"), "{html}");
}

#[test]
fn chip_accepted_rule_fails_when_unchecked_and_passes_when_checked() {
    let field = Chip::make("agree").rule(Rule::accepted());
    assert!(!Validator::new().field(&field).is_valid(&json!({})));
    assert!(
        !Validator::new()
            .field(&field)
            .is_valid(&json!({"agree": false}))
    );
    assert!(
        Validator::new()
            .field(&field)
            .is_valid(&json!({"agree": true}))
    );
}

fn colors() -> ChipGroup {
    ChipGroup::make("colors").options([
        ChipOption::new("red", "Red"),
        ChipOption::new("blue", "Blue"),
        ChipOption::new("green", "Green").disabled(),
    ])
}

#[test]
fn group_single_select_uses_radio_semantics() {
    let html = render_group(&colors(), json!({}));
    assert_eq!(html.matches("type=\"radio\"").count(), 3, "{html}");
    assert!(!html.contains("type=\"checkbox\""), "{html}");
    assert!(!html.contains("data-livecell-value=\"array\""), "{html}");
}

#[test]
fn group_multiple_select_uses_checkbox_semantics_and_registers_options() {
    let html = render_group(&colors().multiple(), json!({}));
    assert_eq!(html.matches("type=\"checkbox\"").count(), 3, "{html}");
    assert!(html.contains("data-livecell-value=\"array\""), "{html}");
}

#[test]
fn group_stored_selection_wins_over_the_declared_default() {
    let field = colors().value("red");
    let stored = render_group(&field, json!({"colors": "blue"}));
    assert!(input_tag(&stored, "blue").contains(" checked"), "{stored}");
    assert!(!input_tag(&stored, "red").contains(" checked"), "{stored}");
}

#[test]
fn group_disabled_option_only_disables_its_own_input() {
    let html = render_group(&colors(), json!({}));
    assert_eq!(html.matches(" disabled").count(), 1, "{html}");
}

#[test]
fn group_required_without_a_submitted_value_fails_validation() {
    let field = colors().required();
    assert!(!Validator::new().field(&field).is_valid(&json!({})));
    assert!(
        Validator::new()
            .field(&field)
            .is_valid(&json!({"colors": "red"}))
    );
}

#[test]
fn group_option_labels_stay_escaped() {
    let html = render_group(
        &ChipGroup::make("colors").options([ChipOption::new("raw", "<b>Red</b>")]),
        json!({}),
    );
    assert!(html.contains("&lt;b&gt;Red&lt;/b&gt;"), "{html}");
    assert!(!html.contains("<b>Red</b>"), "{html}");
}

#[test]
fn group_links_to_its_field_label_with_group_role() {
    let html = render_group(&colors().label("Colors"), json!({}));
    assert!(html.contains("id=\"colors-label\""), "{html}");
    assert!(html.contains("aria-labelledby=\"colors-label\""), "{html}");
    assert!(html.contains("role=\"group\""), "{html}");
}
