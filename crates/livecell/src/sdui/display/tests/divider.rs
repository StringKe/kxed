use super::attribute;
use crate::sdui::display::{Divider, DividerLabelPosition};

#[test]
fn plain_horizontal_divider_is_a_bare_rule() {
    let html = Divider::make().render_to_string();
    assert_eq!(html, "<hr class=\"kxed-divider\">");
}

#[test]
fn vertical_divider_reports_its_orientation_and_carries_no_label() {
    let html = Divider::vertical().label("ignored").render_to_string();
    assert_eq!(
        html,
        "<div class=\"kxed-divider kxed-divider-vertical\" role=\"separator\" aria-orientation=\"vertical\"></div>"
    );
}

#[test]
fn labelled_divider_wraps_the_text_and_escapes_it() {
    let html = Divider::make()
        .label("<b>Section</b>")
        .label_position(DividerLabelPosition::Left)
        .render_to_string();
    assert_eq!(attribute(&html, "data-label-position"), Some("left"));
    assert!(
        html.contains("<span class=\"kxed-divider-text\"><!--kx:t-->&lt;b&gt;Section&lt;/b&gt;<!--/kx:t--></span>"),
        "{html}"
    );
    assert_eq!(html.matches("kxed-divider-line").count(), 2);
    assert!(!html.contains("<b>Section</b>"));
}
