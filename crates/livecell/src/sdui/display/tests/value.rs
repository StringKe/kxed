use crate::sdui::{
    render_with_assets, CopyButton, Currency, EmptyValue, MoneyValue, RenderSink, SchemaComponent,
    Size,
};

/// 渲染一个组件并返回 HTML 与上浮资产的调试串，断言只看登记了哪些文件。
fn rendered(component: &impl SchemaComponent) -> (String, String) {
    let (html, assets) = render_with_assets(|sink: &mut RenderSink<'_>| {
        component.render_schema(&crate::sdui::ClosureCtx::empty(), sink)
    });
    (html, format!("{assets:?}"))
}

#[test]
fn copy_button_standalone_uses_default_labels_and_registers_its_script() {
    let (html, assets) = rendered(&CopyButton::make("sk-123").size(Size::Xs));
    assert!(html.contains("data-livecell-copy=\"sk-123\""), "{html}");
    assert!(html.contains("data-kxed-copy-button"), "{html}");
    assert!(html.contains("kxed-button-subtle"), "{html}");
    assert!(html.contains("kxed-color-gray"), "{html}");
    assert!(html.contains("aria-label=\"Copy\""), "{html}");
    assert!(html.contains("data-kxed-copy-done=\"Copied\""), "{html}");
    assert!(assets.contains("ui-extras"), "{assets}");
}

#[test]
fn copy_button_label_overrides_hover_text_and_accessible_name() {
    let html = CopyButton::make("x").label("Copy key").render_to_string();
    assert!(html.contains("aria-label=\"Copy key\""), "{html}");
}

#[test]
fn copy_button_copied_label_overrides_done_text() {
    let html = CopyButton::make("x")
        .copied_label("Done")
        .render_to_string();
    assert!(html.contains("data-kxed-copy-done=\"Done\""), "{html}");
}

#[test]
fn money_value_formats_minor_units_with_sign_and_semantic_color() {
    let usd = Currency::from_static("USD");
    let (html, assets) = rendered(&MoneyValue::make(-123456).currency(usd).signed().colored());
    assert!(
        html.contains("kxed-money-value kxed-money-negative"),
        "{html}"
    );
    assert!(html.contains("data-kxed-money-sign=\"negative\""), "{html}");
    assert!(html.contains("-$1,234.56"), "{html}");
    assert!(assets.contains("table-column.css"), "{assets}");

    let text = MoneyValue::make("250").currency(usd).render_to_string();
    assert!(text.contains("$2.50"), "{text}");
    assert!(!text.contains("kxed-money-positive"), "{text}");
}

#[test]
fn money_value_decimal_formats_string_amount_and_colors_by_sign() {
    let html = MoneyValue::decimal("-1234.50", "USD")
        .colored()
        .render_to_string();
    assert!(html.contains("-$1,234.50"), "{html}");
    assert!(
        html.contains("kxed-money-value kxed-money-negative"),
        "{html}"
    );
    let zero = MoneyValue::decimal("0.00", "USD")
        .colored()
        .render_to_string();
    assert!(zero.contains("kxed-money-zero"), "{zero}");
}

#[test]
fn money_value_decimal_unknown_code_appends_escaped_code() {
    let html = MoneyValue::decimal("1234.50", "<b>").render_to_string();
    assert!(html.contains("1,234.50 &lt;b&gt;"), "{html}");
    assert!(html.contains("data-kxed-money-unknown-currency"), "{html}");
}

#[test]
fn unparseable_money_value_falls_back_to_the_empty_placeholder() {
    let html = MoneyValue::make("n/a").render_to_string();
    assert!(html.contains("kxed-cell-empty"), "{html}");
}

#[test]
fn empty_value_renders_the_muted_dash_and_its_stylesheet() {
    let (html, assets) = rendered(&EmptyValue::make());
    assert!(html.contains("class=\"kxed-cell-empty\""), "{html}");
    let bare = html.replace("<!--kx:t-->", "").replace("<!--/kx:t-->", "");
    assert!(bare.contains("kxed-cell-empty\">—</span>"), "{html}");
    assert!(assets.contains("data-display.css"), "{assets}");
}
