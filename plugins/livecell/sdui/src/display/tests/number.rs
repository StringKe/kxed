use crate::display::{format_number, NumberFormatter};

#[test]
fn grouping_precision_and_sign_follow_the_declared_separators() {
    for (value, precision, thousands, decimal, expected) in [
        (1_234_567.0, None, ",", ".", "1,234,567"),
        (-9876.5, Some(2), ".", ",", "-9.876,50"),
        (1000.0, Some(0), ",", ".", "1,000"),
    ] {
        assert_eq!(
            format_number(value, precision, thousands, decimal),
            expected
        );
    }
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

/// 与 zh-CN、en-US 的 `Intl.NumberFormat` 货币格式相同：负号在符号前，符号是代码时同样如此。
#[test]
fn currency_puts_the_minus_sign_before_the_symbol() {
    for (value, symbol, expected) in [
        (-345.0, "¥", "-¥345.00"),
        (-1234.5, "$", "-$1,234.50"),
        (-12.5, "USD ", "-USD 12.50"),
        (345.0, "¥", "¥345.00"),
        (-0.001, "¥", "¥0.00"),
        (f64::NAN, "¥", "-"),
    ] {
        let html = NumberFormatter::make(value)
            .currency(symbol)
            .render()
            .into_string();
        assert_eq!(
            html,
            format!("<span class=\"kxed-number\">{expected}</span>")
        );
    }
}
