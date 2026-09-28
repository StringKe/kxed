use crate::display::{format_number, NumberFormatter};

#[test]
fn default_formatting_groups_by_thousands() {
    assert_eq!(format_number(1_234_567.0, None, ",", "."), "1,234,567");
}

#[test]
fn precision_pads_and_negative_numbers_keep_their_sign() {
    assert_eq!(format_number(-9876.5, Some(2), ".", ","), "-9.876,50");
    assert_eq!(format_number(1000.0, Some(0), ",", "."), "1,000");
}

#[test]
fn non_finite_values_render_as_a_placeholder() {
    assert_eq!(format_number(f64::NAN, None, ",", "."), "-");
    assert_eq!(format_number(f64::INFINITY, Some(2), ",", "."), "-");
}

#[test]
fn component_applies_prefix_suffix_and_escapes_them() {
    let html = NumberFormatter::make(-1234.5)
        .precision(2)
        .prefix("<b>$</b>")
        .suffix(" USD")
        .render()
        .into_string();
    assert_eq!(
        html,
        "<span class=\"kxed-number\">&lt;b&gt;$&lt;/b&gt;-1,234.50 USD</span>"
    );
}
