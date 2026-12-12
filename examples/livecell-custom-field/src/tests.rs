//! 断言第三方字段经公开扩展点拿到的渲染结果，不读框架源码文本。

use crate::rating::Rating;
use kxed::plugins::livecell::sdui::{ClosureCtx, Schema, SchemaComponent, Section};

fn render(component: impl SchemaComponent) -> String {
    let mut buf = kxed::view::HtmlBuffer::new();
    let mut assets = kxed::view::AssetCollector::new();
    let mut sink = kxed::view::RenderSink::new(&mut buf, &mut assets);
    Schema::new()
        .component(component)
        .render(&ClosureCtx::empty(), &mut sink);
    buf.into_string()
}

#[test]
fn custom_field_gets_framework_chrome() {
    let html = render(
        Rating::make("score")
            .label("Score")
            .helper_text("1 to 5")
            .required(),
    );
    assert!(html.contains(r#"<div class="kxed-field""#), "{html}");
    assert!(html.contains(r#"class="kxed-label""#), "{html}");
    assert!(
        html.contains(r#"class="kxed-required""#) && html.contains(r#"aria-hidden="true""#),
        "{html}"
    );
    assert!(
        html.contains(r#"id="score-helper""#) && html.contains(r#"class="kxed-helper""#),
        "{html}"
    );
    assert!(html.contains(r#"aria-required="true""#), "{html}");
}

#[test]
fn custom_field_renders_validation_error() {
    let html = render(Rating::make("score").label("Score").error("Pick a rating"));
    assert!(
        html.contains(r#"class="kxed-field kxed-field-invalid""#),
        "{html}"
    );
    assert!(
        html.contains(r#"data-livecell-error-for="score""#),
        "{html}"
    );
    assert!(html.contains(r#"aria-describedby="score-error""#), "{html}");
}

#[test]
fn custom_slot_inherits_input_base_class() {
    let html = render(Rating::make("score").stars(3));
    assert!(html.contains(r#"class="demo-rating""#), "{html}");
    assert_eq!(
        html.matches(r#"class="kxed-input demo-rating-star""#)
            .count(),
        3,
        "{html}"
    );
}

#[test]
fn generated_builders_reach_the_control() {
    let html = render(
        Rating::make("score")
            .stars(1)
            .class("demo-rating-lg")
            .live()
            .disabled(),
    );
    assert!(
        html.contains(r#"class="kxed-input demo-rating-star demo-rating-lg""#),
        "{html}"
    );
    assert!(
        html.contains(r#"data-livecell-model="field:score""#),
        "{html}"
    );
    assert!(
        html.contains(" disabled") && html.contains(r#"name="score""#),
        "{html}"
    );
}

#[test]
fn custom_field_composes_into_layouts() {
    let html = render(
        Section::make("Feedback").schema(Schema::new().component(Rating::make("score").stars(2))),
    );
    let body = html
        .split(r#"class="kxed-section-body""#)
        .nth(1)
        .unwrap_or_default();
    assert!(body.contains(r#"class="demo-rating""#), "{html}");
    assert_eq!(body.matches(r#"type="radio""#).count(), 2, "{html}");
}

#[test]
fn readonly_stars_render_disabled_without_binding() {
    let html = render(Rating::make("score").stars(2).value("1").readonly());
    assert_eq!(
        html.matches(r#"data-kxed-readonly="true""#).count(),
        2,
        "{html}"
    );
    assert_eq!(html.matches(" disabled ").count(), 2, "{html}");
    assert!(!html.contains("data-livecell-bind"), "{html}");
    assert!(!html.contains("aria-readonly"), "{html}");
    assert!(!html.contains(" readonly"), "{html}");
}

#[test]
fn selected_star_is_checked() {
    let html = render(Rating::make("score").stars(5).value("4"));
    assert!(
        html.contains(r#"id="score-4""#)
            && html.contains(r#"class="kxed-input demo-rating-star""#)
            && html.contains(r#"data-livecell-bind="field:score""#)
            && html.contains(r#"value="4" checked"#),
        "{html}"
    );
    assert_eq!(html.matches("checked").count(), 1, "{html}");
}
