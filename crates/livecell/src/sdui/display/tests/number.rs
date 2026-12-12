use crate::sdui::display::{format_number, NumberFormatter};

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
        .render_to_string();
    assert_eq!(
        html,
        "<span class=\"kxed-number\"><!--kx:t-->&lt;b&gt;$&lt;/b&gt;-1,234.50 USD<!--/kx:t--></span>"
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
            .render_to_string();
        assert_eq!(
            html,
            format!("<span class=\"kxed-number\"><!--kx:t-->{expected}<!--/kx:t--></span>")
        );
    }
}

/// `Stat` 与数值 entry 打开 `viewer_locale` 后按页面语言格式化，未打开时输出不变。
#[test]
fn viewer_locale_stats_and_entries_format_in_the_page_language() {
    use crate::sdui::i18n::Locale;
    use crate::sdui::{
        render_to_string, ClosureCtx, Infolist, NumberEntry, SchemaComponentExt, Stat,
    };
    let zh = Locale::parse("zh-CN").unwrap();
    for (locale, usd) in [(Locale::en(), "-$1,234.50"), (zh, "-US$1,234.50")] {
        let ctx = ClosureCtx::empty().with_language(&locale, None);
        let stat = |stat: Stat| render_to_string(|sink| stat.render(&ctx, sink));
        let revenue = stat(
            Stat::number("Revenue", -1234.5)
                .currency("USD")
                .viewer_locale(),
        );
        assert!(
            revenue.contains(&format!("><!--kx:t-->{usd}<!--/kx:t--></span>")),
            "{revenue}"
        );
        let count = stat(
            Stat::number("Orders", 1_234_567.891)
                .precision(2)
                .viewer_locale(),
        );
        assert!(
            count.contains("><!--kx:t-->1,234,567.89<!--/kx:t--></span>"),
            "{count}"
        );
        let plain = stat(Stat::number("Refund", -1234.5).currency("USD "));
        assert!(
            plain.contains("><!--kx:t-->-USD 1,234.50<!--/kx:t--></span>"),
            "{plain}"
        );

        let entry = Infolist::make(serde_json::json!({"amount": -1234.5}))
            .entry(
                NumberEntry::make("amount")
                    .currency("USD")
                    .suffix(" net")
                    .viewer_locale(),
            )
            .render_schema_to_string(&ctx);
        assert!(
            entry.contains(&format!("><!--kx:t-->{usd} net<!--/kx:t--><")),
            "{entry}"
        );
    }
}
