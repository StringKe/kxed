use super::{SegmentedControl, SegmentedOption};
use crate::sdui::schema::{ClosureCtx, Validator};
use crate::sdui::{PreEscaped, RenderOperation, SchemaComponentExt, Size, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render(field: &SegmentedControl, state: Value) -> String {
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

fn plan() -> SegmentedControl {
    SegmentedControl::make("plan").options([
        SegmentedOption::new("basic", "Basic"),
        SegmentedOption::new("pro", "Pro"),
        SegmentedOption::new("enterprise", "Enterprise").disabled(),
    ])
}

#[test]
fn renders_one_radio_per_option_inside_a_shared_label() {
    let html = render(&plan(), json!({}));
    assert!(html.contains("class=\"kxed-segmented\""), "{html}");
    assert_eq!(html.matches("type=\"radio\"").count(), 3, "{html}");
    assert!(html.contains("value=\"basic\""), "{html}");
    assert!(html.contains("value=\"pro\""), "{html}");
    assert!(html.contains("value=\"enterprise\""), "{html}");
    assert!(html.contains("Basic"));
    assert!(html.contains("Pro"));
}

#[test]
fn hidden_radios_do_not_take_the_track_class() {
    let html = render(&plan(), json!({}));
    for value in ["basic", "pro", "enterprise"] {
        let input = input_tag(&html, value);
        assert!(
            input.contains("class=\"kxed-segmented-input kxed-sr-only\""),
            "{input}"
        );
    }
}

#[test]
fn icons_are_hidden_from_assistive_technology() {
    let html = render(
        &SegmentedControl::make("view").options([
            SegmentedOption::new("grid", "Grid").icon(PreEscaped("<svg></svg>".to_string()))
        ]),
        json!({}),
    );
    assert!(html.contains("kxed-segmented-icon"), "{html}");
    assert!(html.contains("aria-hidden=\"true\""), "{html}");
    assert!(html.contains("<svg></svg>"), "{html}");
}

#[test]
fn full_width_and_size_reach_the_markup() {
    let html = render(&plan().full_width().size(Size::Xs), json!({}));
    assert!(html.contains("kxed-segmented-full-width"), "{html}");
    assert!(html.contains("data-kxed-size=\"xs\""), "{html}");
}

#[test]
fn the_disabled_option_only_disables_its_own_input() {
    let html = render(&plan(), json!({}));
    assert_eq!(html.matches(" disabled").count(), 1, "{html}");
    let enterprise_start = html
        .find("value=\"enterprise\"")
        .expect("enterprise renders");
    let tag_start = html[..enterprise_start]
        .rfind("<input")
        .expect("input opens");
    let tag_end = html[tag_start..].find('>').unwrap() + tag_start;
    assert!(html[tag_start..=tag_end].contains("disabled"), "{html}");
}

#[test]
fn stored_value_wins_over_the_declared_default() {
    let field = plan().value("basic");
    let stored = render(&field, json!({"plan": "pro"}));
    assert!(input_tag(&stored, "pro").contains(" checked"), "{stored}");
    assert!(
        !input_tag(&stored, "basic").contains(" checked"),
        "{stored}"
    );

    let declared = render(&field, json!({}));
    assert!(
        input_tag(&declared, "basic").contains(" checked"),
        "{declared}"
    );
}

#[test]
fn required_segmented_control_without_a_submitted_value_fails_validation() {
    let field = plan().required();
    assert!(!Validator::new().field(&field).is_valid(&json!({})));
    assert!(
        Validator::new()
            .field(&field)
            .is_valid(&json!({"plan": "pro"}))
    );
}

#[test]
fn option_labels_stay_escaped() {
    let html = render(
        &SegmentedControl::make("view")
            .options([SegmentedOption::new("raw", "<script>alert(1)</script>")]),
        json!({}),
    );
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
    assert!(!html.contains("<script>alert(1)</script>"), "{html}");
}

#[test]
fn segmented_group_links_to_its_label_with_radiogroup_role() {
    let html = render(&plan().label("Plan"), json!({}));
    assert!(html.contains("id=\"plan-label\""), "{html}");
    assert!(html.contains("aria-labelledby=\"plan-label\""), "{html}");
    assert!(html.contains("role=\"radiogroup\""), "{html}");
}
