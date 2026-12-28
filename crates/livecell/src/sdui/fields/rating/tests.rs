use super::Rating;
use crate::sdui::schema::{ClosureCtx, Validator};
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render(field: &Rating, state: Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    field.render_schema_to_string(&ctx)
}

#[test]
fn renders_a_native_radiogroup_with_one_input_per_star_and_screen_reader_labels() {
    let html = render(&Rating::make("score").count(3u16), json!({}));
    assert!(html.contains("role=\"radiogroup\""), "{html}");
    assert_eq!(html.matches("type=\"radio\"").count(), 3, "{html}");
    assert!(html.contains("value=\"1\""), "{html}");
    assert!(html.contains("value=\"2\""), "{html}");
    assert!(html.contains("value=\"3\""), "{html}");
    assert!(html.contains("1 / 3"), "{html}");
    assert!(html.contains("kxed-rating-star"), "{html}");
}

#[test]
fn allow_half_doubles_the_options_with_half_step_values() {
    let html = render(&Rating::make("score").count(2u16).allow_half(), json!({}));
    assert_eq!(html.matches("type=\"radio\"").count(), 4, "{html}");
    assert!(html.contains("value=\"0.5\""), "{html}");
    assert!(html.contains("value=\"1.5\""), "{html}");
    assert!(html.contains("kxed-rating-star-half"), "{html}");
    assert!(html.contains("data-kxed-half"), "{html}");
}

#[test]
fn allow_clear_adds_a_zero_value_option_because_radios_cannot_self_uncheck() {
    let with_clear = render(&Rating::make("score").count(3u16).allow_clear(), json!({}));
    assert!(with_clear.contains("kxed-rating-clear"), "{with_clear}");
    assert!(with_clear.contains("value=\"0\""), "{with_clear}");

    let without_clear = render(&Rating::make("score").count(3u16), json!({}));
    assert!(
        !without_clear.contains("kxed-rating-clear"),
        "{without_clear}"
    );
}

#[test]
fn options_render_in_ascending_order_after_the_clear_option() {
    let html = render(
        &Rating::make("score").count(2u16).allow_half().allow_clear(),
        json!({}),
    );
    let positions: Vec<usize> = ["0", "0.5", "1", "1.5", "2"]
        .iter()
        .map(|value| {
            html.find(&format!("value=\"{value}\""))
                .expect("option renders")
        })
        .collect();
    assert!(positions.is_sorted(), "{html}");
}

#[test]
fn stored_value_wins_over_the_declared_default_and_checks_the_matching_star() {
    let field = Rating::make("score").count(5u16).value("2");
    let stored = render(&field, json!({"score": "4"}));
    let star_4 = extract_tag(&stored, "4");
    assert!(star_4.contains("checked"), "{stored}");
    let star_2 = extract_tag(&stored, "2");
    assert!(!star_2.contains("checked"), "{stored}");

    let declared = render(&field, json!({}));
    let star_2 = extract_tag(&declared, "2");
    assert!(star_2.contains("checked"), "{declared}");
    let star_4 = extract_tag(&declared, "4");
    assert!(!star_4.contains("checked"), "{declared}");
}

#[test]
fn disabled_stars_carry_the_disabled_attribute_on_every_input() {
    let html = render(&Rating::make("score").count(3u16).disabled(), json!({}));
    assert_eq!(html.matches(" disabled").count(), 3, "{html}");
}

#[test]
fn readonly_renders_a_non_interactive_image_instead_of_form_controls() {
    let html = render(
        &Rating::make("score")
            .count(5u16)
            .value("3.5")
            .allow_half()
            .readonly(),
        json!({}),
    );
    assert!(html.contains("role=\"img\""), "{html}");
    assert!(!html.contains("type=\"radio\""), "{html}");
    assert!(html.contains("aria-label=\"3.5 / 5\""), "{html}");
    assert_eq!(
        html.matches("data-filled").count(),
        4,
        "3 full + 1 half\n{html}"
    );
}

#[test]
fn required_rating_without_a_submitted_value_fails_validation() {
    let field = Rating::make("score").required();
    assert!(!Validator::new().field(&field).is_valid(&json!({})));
    assert!(
        Validator::new()
            .field(&field)
            .is_valid(&json!({"score": "4"}))
    );
}

#[test]
fn the_field_label_stays_escaped() {
    let html = render(&Rating::make("score").label("<b>Score</b>"), json!({}));
    assert!(html.contains("&lt;b&gt;Score&lt;/b&gt;"), "{html}");
    assert!(!html.contains("<b>Score</b>"), "{html}");
}

#[test]
fn rating_group_links_to_its_field_label() {
    let html = render(&Rating::make("score").label("Score").count(3u16), json!({}));
    assert!(html.contains("id=\"score-label\""), "{html}");
    assert!(html.contains("aria-labelledby=\"score-label\""), "{html}");
    assert!(html.contains("role=\"radiogroup\""), "{html}");
}

/// 按 `value="{value}"` 定位到单个 `<input>` 标签，避免逐属性匹配受属性写出顺序影响。
fn extract_tag<'a>(html: &'a str, value: &str) -> &'a str {
    let marker = format!("value=\"{value}\"");
    let start = html.find(&marker).expect("star input renders");
    let tag_start = html[..start].rfind("<input").expect("input tag opens");
    let tag_end = html[tag_start..].find('>').expect("input tag closes") + tag_start;
    &html[tag_start..=tag_end]
}
