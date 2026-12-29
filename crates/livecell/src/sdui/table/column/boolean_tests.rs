use super::{BadgeColumn, BooleanColumn, NumberColumn, PreparedColumn, TableColumn, TextColumn};
use crate::i18n::Locale;
use crate::sdui::table::records::Record;
use crate::sdui::{ClosureCtx, Color, Lazy, RenderSink, push_assets, render_to_string};
use serde_json::{Value, json};

fn cell_with_locale(column: &dyn TableColumn, value: Value, locale: &Locale) -> String {
    let record = Record::new("1", value);
    let base = ClosureCtx::empty();
    let ctx = base.for_record(record.value()).with_language(locale, None);
    let chrome = column.column();
    let prepared = PreparedColumn::new(chrome, ctx, &record, "$table.demo");
    let html = render_to_string(|sink| {
        push_assets(sink, &chrome.assets);
        let attrs = chrome.cell_attributes(&ctx);
        let body = Lazy(|s: &mut RenderSink<'_>| {
            prepared.wrap_cell_tooltip(
                Lazy(|inner: &mut RenderSink<'_>| column.cell(&prepared, inner)),
                s,
            );
        });
        sink.render(crate::view! { <td ..&attrs>{&body}</td> });
    });
    crate::sdui::csp_subset::assert_csp_subset(&html);
    crate::sdui::table::tests::support::strip_kx_anchors(&html)
}

#[test]
fn boolean_column_parses_bool_numbers_strings_and_renders_semantic_badges() {
    let en = Locale::en();
    let zh = Locale::parse("zh-CN").expect("zh-CN");
    let col = BooleanColumn::make("active");

    for truthy in [
        json!(true),
        json!(1),
        json!(1.0),
        json!("true"),
        json!(" TRUE "),
        json!("on"),
        json!("YES"),
        json!("1"),
    ] {
        let html_en = cell_with_locale(&col, json!({"active": truthy}), &en);
        assert!(
            html_en.contains(
                "<span class=\"kxed-badge kxed-color-success\" data-variant=\"light\">Yes</span>"
            ),
            "{html_en}"
        );
        let html_zh = cell_with_locale(&col, json!({"active": truthy}), &zh);
        assert!(
            html_zh.contains(
                "<span class=\"kxed-badge kxed-color-success\" data-variant=\"light\">是</span>"
            ),
            "{html_zh}"
        );
    }

    for falsy in [
        json!(false),
        json!(0),
        json!(0.0),
        json!("false"),
        json!(" off "),
        json!("No"),
        json!("0"),
    ] {
        let html_en = cell_with_locale(&col, json!({"active": falsy}), &en);
        assert!(
            html_en.contains(
                "<span class=\"kxed-badge kxed-color-gray\" data-variant=\"light\">No</span>"
            ),
            "{html_en}"
        );
        let html_zh = cell_with_locale(&col, json!({"active": falsy}), &zh);
        assert!(
            html_zh.contains(
                "<span class=\"kxed-badge kxed-color-gray\" data-variant=\"light\">否</span>"
            ),
            "{html_zh}"
        );
    }
}

#[test]
fn boolean_column_renders_soft_dash_for_null_and_empty_values() {
    let en = Locale::en();
    let col = BooleanColumn::make("active");

    for empty in [json!({}), json!({"active": null}), json!({"active": "  "})] {
        let html = cell_with_locale(&col, empty, &en);
        assert!(
            html.contains("<span class=\"kxed-cell-empty\">—</span>"),
            "{html}"
        );
        assert!(!html.contains("kxed-badge"), "{html}");
    }
}

#[test]
fn boolean_column_supports_presets_custom_labels_colors_and_icon_mode() {
    let en = Locale::en();
    let zh = Locale::parse("zh-CN").expect("zh-CN");

    let enabled = BooleanColumn::make("active").enabled();
    assert!(cell_with_locale(&enabled, json!({"active": true}), &zh).contains(">已启用</span>"));
    assert!(cell_with_locale(&enabled, json!({"active": false}), &zh).contains(">已停用</span>"));
    assert!(cell_with_locale(&enabled, json!({"active": true}), &en).contains(">Enabled</span>"));
    assert!(cell_with_locale(&enabled, json!({"active": false}), &en).contains(">Disabled</span>"));

    let on_off = BooleanColumn::make("active").on_off();
    assert!(cell_with_locale(&on_off, json!({"active": true}), &zh).contains(">开启</span>"));
    assert!(cell_with_locale(&on_off, json!({"active": false}), &zh).contains(">关闭</span>"));
    assert!(cell_with_locale(&on_off, json!({"active": true}), &en).contains(">On</span>"));
    assert!(cell_with_locale(&on_off, json!({"active": false}), &en).contains(">Off</span>"));

    let custom = BooleanColumn::make("active")
        .enabled()
        .true_label("在线")
        .false_label("离线")
        .true_color(Color::Info)
        .false_color(Color::Danger);
    let t = cell_with_locale(&custom, json!({"active": true}), &en);
    let f = cell_with_locale(&custom, json!({"active": false}), &en);
    assert!(
        t.contains("<span class=\"kxed-badge kxed-color-info\" data-variant=\"light\">在线</span>"),
        "{t}"
    );
    assert!(
        f.contains(
            "<span class=\"kxed-badge kxed-color-danger\" data-variant=\"light\">离线</span>"
        ),
        "{f}"
    );

    let icon = BooleanColumn::make("active").enabled().as_icon();
    let icon_true = cell_with_locale(&icon, json!({"active": true}), &zh);
    let icon_false = cell_with_locale(&icon, json!({"active": false}), &zh);
    assert!(icon_true.contains("kxed-color-success"), "{icon_true}");
    assert!(icon_true.contains("role=\"img\""), "{icon_true}");
    assert!(icon_true.contains("aria-label=\"已启用\""), "{icon_true}");
    assert!(icon_true.contains("<svg"), "{icon_true}");
    assert!(icon_false.contains("kxed-color-gray"), "{icon_false}");
    assert!(icon_false.contains("aria-label=\"已停用\""), "{icon_false}");
    assert!(icon_false.contains("<svg"), "{icon_false}");
}

#[test]
fn text_column_formats_json_bools_as_semantic_badges_unless_raw_or_formatted() {
    let en = Locale::en();
    let zh = Locale::parse("zh-CN").expect("zh-CN");
    let col = TextColumn::make("verified");

    let en_true = cell_with_locale(&col, json!({"verified": true}), &en);
    assert!(
        en_true.contains(
            "<span class=\"kxed-badge kxed-color-success\" data-variant=\"light\">Yes</span>"
        ),
        "{en_true}"
    );
    let zh_false = cell_with_locale(&col, json!({"verified": false}), &zh);
    assert!(
        zh_false.contains(
            "<span class=\"kxed-badge kxed-color-gray\" data-variant=\"light\">否</span>"
        ),
        "{zh_false}"
    );

    // 普通字符串 "true" 不受影响，仍按纯文本渲染。
    let string_true = cell_with_locale(&col, json!({"verified": "true"}), &en);
    assert!(string_true.contains(">true</td>"), "{string_true}");
    assert!(!string_true.contains("kxed-badge"), "{string_true}");

    // 显式 raw_bool() 输出原始 "true" / "false"。
    let raw = TextColumn::make("verified").raw_bool();
    let raw_true = cell_with_locale(&raw, json!({"verified": true}), &zh);
    assert!(raw_true.contains(">true</td>"), "{raw_true}");
    assert!(!raw_true.contains("kxed-badge"), "{raw_true}");

    // 自定义 format_state_using 优先。
    let formatted =
        TextColumn::make("verified").format_state_using(|_: &ClosureCtx<'_>| "CUSTOM".to_owned());
    let formatted_html = cell_with_locale(&formatted, json!({"verified": true}), &en);
    assert!(formatted_html.contains(">CUSTOM</td>"), "{formatted_html}");
    assert!(!formatted_html.contains("kxed-badge"), "{formatted_html}");
}

#[test]
fn badge_column_label_for_and_labels_map_enum_display_text() {
    let en = Locale::en();
    let col = BadgeColumn::make("status")
        .labels([("active", "正常"), ("pending", "待审核")])
        .label_for("pending", "审核中")
        .color_for("active", Color::Success)
        .color_for("pending", Color::Warning);

    let active = cell_with_locale(&col, json!({"status": "active"}), &en);
    assert!(
        active.contains(
            "<span class=\"kxed-badge kxed-color-success\" data-variant=\"light\">正常</span>"
        ),
        "{active}"
    );
    let pending = cell_with_locale(&col, json!({"status": "pending"}), &en);
    assert!(
        pending.contains(
            "<span class=\"kxed-badge kxed-color-warning\" data-variant=\"light\">审核中</span>"
        ),
        "{pending}"
    );
    let unmapped = cell_with_locale(&col, json!({"status": "archived"}), &en);
    assert!(unmapped.contains(">archived</span>"), "{unmapped}");
}

#[test]
fn number_column_currency_field_formats_fixed_point_strings_with_grouping() {
    let en = Locale::en();
    let col = NumberColumn::make("amount").currency_field("currency");

    let brl = cell_with_locale(
        &col,
        json!({"amount": "1703200.00", "currency": "BRL"}),
        &en,
    );
    assert!(brl.contains("kxed-table-number"), "{brl}");
    assert!(brl.contains(">BRL 1,703,200.00</td>"), "{brl}");

    let inr = cell_with_locale(&col, json!({"amount": "-4500.5", "currency": "INR"}), &en);
    assert!(inr.contains(">-INR 4,500.50</td>"), "{inr}");

    let symbol = cell_with_locale(&col, json!({"amount": "1234.50", "currency": "¥"}), &en);
    assert!(symbol.contains(">¥1,234.50</td>"), "{symbol}");

    let no_currency =
        cell_with_locale(&col, json!({"amount": "1703200.00", "currency": null}), &en);
    assert!(no_currency.contains(">1,703,200.00</td>"), "{no_currency}");
}

#[cfg(feature = "fly")]
#[test]
fn table_widget_renders_booleans_as_badges_and_null_as_soft_dash() {
    use crate::fly::dashboard::{TableWidget, TableWidgetColumn};
    use crate::sdui::Widget;

    let widget = TableWidget::make("Status")
        .column("enabled", "Enabled")
        .column("note", "Note")
        .column_with(TableWidgetColumn::make("custom", "Custom").format(|v| format!("raw:{v}")))
        .rows([
            json!({"enabled": true, "note": null, "custom": true}),
            json!({"enabled": false, "note": "ok", "custom": false}),
        ]);

    let zh = Locale::parse("zh-CN").expect("zh-CN");
    let ctx_zh = ClosureCtx::empty().with_language(&zh, None);
    let html_zh = crate::sdui::table::tests::support::strip_kx_anchors(&render_to_string(|sink| {
        widget.body(&ctx_zh, sink)
    }));
    assert!(
        html_zh.contains(
            "<span class=\"kxed-badge kxed-color-success\" data-variant=\"light\">是</span>"
        ),
        "{html_zh}"
    );
    assert!(
        html_zh.contains(
            "<span class=\"kxed-badge kxed-color-gray\" data-variant=\"light\">否</span>"
        ),
        "{html_zh}"
    );
    assert!(
        html_zh.contains("<span class=\"kxed-cell-empty\">—</span>"),
        "{html_zh}"
    );
    assert!(html_zh.contains(">raw:true</td>"), "{html_zh}");
    assert!(!html_zh.contains(">true</td>"), "{html_zh}");

    let en = Locale::en();
    let ctx_en = ClosureCtx::empty().with_language(&en, None);
    let html_en = crate::sdui::table::tests::support::strip_kx_anchors(&render_to_string(|sink| {
        widget.body(&ctx_en, sink)
    }));
    assert!(html_en.contains(">Yes</span>"), "{html_en}");
    assert!(html_en.contains(">No</span>"), "{html_en}");
}
