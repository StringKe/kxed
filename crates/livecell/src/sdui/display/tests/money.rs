//! `MoneyColumn`、`MoneyEntry` 零 `f64` 渲染、防 XSS 降级、跨币种汇总保护与 WCAG AA 对比度验证。

use crate::sdui::infolist::{Infolist, MoneyEntry};
use crate::sdui::table::column::{ColumnAlign, MoneyColumn, PreparedColumn, TableColumn};
use crate::sdui::table::Record;
use crate::sdui::{render_to_string, ClosureCtx};
use kxed_utils::money::Currency;
use serde_json::json;

fn render_column_cell(col: &MoneyColumn, data: serde_json::Value) -> String {
    let record = Record::new("r1", data);
    let base = ClosureCtx::empty();
    let ctx = base.for_record(record.value());
    let prepared = PreparedColumn::new(col.column(), ctx, &record, "$table.orders");
    render_to_string(|sink| col.cell(&prepared, sink))
}

#[test]
fn money_column_renders_tabular_right_aligned_static_and_dynamic_currencies() {
    let col = MoneyColumn::make("amount").currency(Currency::from_static("USD"));
    assert_eq!(col.column().align, ColumnAlign::End);
    let html = render_column_cell(&col, json!({"amount": 123456}));
    assert!(html.contains("font-variant-numeric:tabular-nums"), "{html}");
    assert!(html.contains("kxed-money-value"), "{html}");
    assert!(html.contains("$1,234.56"), "{html}");

    let dyn_col = MoneyColumn::make("amount").currency_field("currency");
    let brl = render_column_cell(&dyn_col, json!({"amount": -123450, "currency": "BRL"}));
    assert!(brl.contains("-R$1,234.50"), "{brl}");

    let jpy = render_column_cell(&dyn_col, json!({"amount": 1500, "currency": "jpy"}));
    assert!(jpy.contains("¥1,500"), "{jpy}");

    let usdt = render_column_cell(&dyn_col, json!({"amount": 250075, "currency": "USDT"}));
    assert!(usdt.contains("2,500.75 USDT"), "{usdt}");

    let major_col = MoneyColumn::make("amount")
        .currency(Currency::from_static("INR"))
        .major_units();
    let inr = render_column_cell(&major_col, json!({"amount": "9007199254740993.99"}));
    assert!(inr.contains("₹9,007,199,254,740,993.99"), "{inr}");

    // 全量 ISO 4217（含 0/2/3 位小数）与合法自定义币种均保留币种标识，绝不退化成裸数字
    let pkr = render_column_cell(&dyn_col, json!({"amount": 621_180_000, "currency": "PKR"}));
    assert!(pkr.contains("PKR 6,211,800.00"), "{pkr}");
    assert!(!pkr.contains("data-kxed-money-unknown-currency"), "{pkr}");

    let bdt = render_column_cell(&dyn_col, json!({"amount": 123450, "currency": "BDT"}));
    assert!(bdt.contains("৳1,234.50"), "{bdt}");

    let mxn = render_column_cell(&dyn_col, json!({"amount": 9999, "currency": "MXN"}));
    assert!(mxn.contains("MX$99.99"), "{mxn}");

    let cop = render_column_cell(&dyn_col, json!({"amount": 500000, "currency": "COP"}));
    assert!(cop.contains("CO$5,000.00"), "{cop}");

    let ngn = render_column_cell(&dyn_col, json!({"amount": 250000, "currency": "NGN"}));
    assert!(ngn.contains("₦2,500.00"), "{ngn}");

    let kwd = render_column_cell(&dyn_col, json!({"amount": 12345, "currency": "KWD"}));
    assert!(kwd.contains("KWD 12.345"), "{kwd}");

    let vnd = render_column_cell(&dyn_col, json!({"amount": 150000, "currency": "VND"}));
    assert!(vnd.contains("₫150,000"), "{vnd}");

    let custom = render_column_cell(&dyn_col, json!({"amount": 1234, "currency": "xyz"}));
    assert!(custom.contains("XYZ 12.34"), "{custom}");
    assert!(
        !custom.contains("data-kxed-money-unknown-currency"),
        "{custom}"
    );
}

#[test]
fn money_column_signed_pnl_colors_and_xss_safe_fallback() {
    let pnl = MoneyColumn::make("pnl")
        .currency(Currency::from_static("USD"))
        .pnl();
    let pos = render_column_cell(&pnl, json!({"pnl": 5000}));
    assert!(pos.contains("kxed-money-positive"), "{pos}");
    assert!(pos.contains("data-kxed-money-sign=\"positive\""), "{pos}");
    assert!(pos.contains("+$50.00"), "{pos}");

    let neg = render_column_cell(&pnl, json!({"pnl": -2550}));
    assert!(neg.contains("kxed-money-negative"), "{neg}");
    assert!(neg.contains("data-kxed-money-sign=\"negative\""), "{neg}");
    assert!(neg.contains("-$25.50"), "{neg}");

    let zero = render_column_cell(&pnl, json!({"pnl": 0}));
    assert!(zero.contains("kxed-money-zero"), "{zero}");
    assert!(zero.contains("data-kxed-money-sign=\"zero\""), "{zero}");
    assert!(zero.contains("$0.00"), "{zero}");

    // 未知币种含 XSS 载荷：绝不 raw 拼接，安全降级并标记未知币种
    let dyn_col = MoneyColumn::make("amount").currency_field("currency");
    let xss = render_column_cell(
        &dyn_col,
        json!({"amount": 10000, "currency": "<script>alert(1)</script>"}),
    );
    assert!(!xss.contains("<script>"), "{xss}");
    assert!(
        xss.contains("data-kxed-money-unknown-currency=\"true\""),
        "{xss}"
    );
    assert!(xss.contains("100.00"), "{xss}");
}

#[test]
fn money_column_summarize_rejects_mixed_or_unknown_currency() {
    let static_col = MoneyColumn::make("amount")
        .currency(Currency::from_static("USD"))
        .summarize();
    let base = ClosureCtx::empty();
    let ok_totals = json!({"amount": 9_007_199_254_740_993i64});
    assert_eq!(
        static_col
            .column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&ok_totals)),
        "$90,071,992,547,409.93"
    );

    let dyn_col = MoneyColumn::make("amount")
        .currency_field("currency")
        .summarize();
    let single_ccy = json!({"amount": 12345, "currency": "BRL"});
    assert_eq!(
        dyn_col
            .column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&single_ccy)),
        "R$123.45"
    );

    let pkr_total = json!({"amount": 621_180_000, "currency": "PKR"});
    assert_eq!(
        dyn_col
            .column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&pkr_total)),
        "PKR 6,211,800.00"
    );

    let kwd_total = json!({"amount": 12345, "currency": "KWD"});
    assert_eq!(
        dyn_col
            .column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&kwd_total)),
        "KWD 12.345"
    );

    let custom_total = json!({"amount": 1234, "currency": "XYZ"});
    assert_eq!(
        dyn_col
            .column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&custom_total)),
        "XYZ 12.34"
    );

    // 混币种或无币种汇总行拒绝混算，返回空串
    let mixed = json!({"amount": 12345, "currency": "MIXED"});
    assert_eq!(
        dyn_col
            .column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&mixed)),
        ""
    );
    let missing_ccy = json!({"amount": 12345});
    assert_eq!(
        dyn_col
            .column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&missing_ccy)),
        ""
    );
}

#[test]
fn money_entry_matches_money_column_formatting_and_colors() {
    let record = json!({
        "revenue": 123456,
        "loss": -5000,
        "ccy": "AED",
        "pkr_amount": 621_180_000,
        "pkr_ccy": "PKR",
        "custom_amount": 1234,
        "custom_ccy": "XYZ",
        "bad_ccy": "<img src=x onerror=alert(1)>",
    });
    let html = Infolist::make(record)
        .entry(
            MoneyEntry::make("revenue")
                .currency(Currency::from_static("USD"))
                .pnl(),
        )
        .entry(
            MoneyEntry::make("loss")
                .currency_field("ccy")
                .colored()
                .with_code(),
        )
        .entry(MoneyEntry::make("pkr_amount").currency_field("pkr_ccy"))
        .entry(MoneyEntry::make("custom_amount").currency_field("custom_ccy"))
        .entry(MoneyEntry::make("revenue").currency_field("bad_ccy"))
        .render_to_string();

    assert!(html.contains("+$1,234.56"), "{html}");
    assert!(html.contains("kxed-money-positive"), "{html}");
    assert!(html.contains("-AED 50.00"), "{html}");
    assert!(html.contains("PKR 6,211,800.00"), "{html}");
    assert!(html.contains("XYZ 12.34"), "{html}");
    assert!(html.contains("kxed-money-negative"), "{html}");
    assert!(!html.contains("<img"), "{html}");
    assert!(html.contains("font-variant-numeric:tabular-nums"), "{html}");
}

/// 实算 `tokens.css` 亮/暗主题盈亏语义色相对亮度对比度，确保严格满足 WCAG AA >= 4.5:1。
#[test]
fn money_pnl_semantic_tokens_meet_wcag_aa_contrast_in_light_and_dark_themes() {
    let tokens = include_str!("../../../../assets/tokens.css");
    let table_css = include_str!("../../../../assets/table-column.css");

    assert!(table_css.contains("var(--kxed-success-text)"));
    assert!(table_css.contains("var(--kxed-danger-text)"));

    let light_bg = extract_hex_token(tokens, "--kxed-white");
    let dark_body = extract_hex_token(tokens, "--kxed-dark-7");
    let dark_surface = extract_hex_token(tokens, "--kxed-dark-6");

    let success_light = extract_hex_token(tokens, "--kxed-green-9");
    let success_dark = extract_hex_token(tokens, "--kxed-green-4");
    let danger_light = extract_hex_token(tokens, "--kxed-red-9");
    let danger_dark = extract_hex_token(tokens, "--kxed-red-3");

    for (label, fg, bg) in [
        ("light success on white", success_light, light_bg),
        ("dark success on body", success_dark, dark_body),
        ("dark success on surface", success_dark, dark_surface),
        ("light danger on white", danger_light, light_bg),
        ("dark danger on body", danger_dark, dark_body),
        ("dark danger on surface", danger_dark, dark_surface),
    ] {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= 4.5,
            "WCAG AA contrast failed for {label}: {ratio:.2}:1 (< 4.5:1)"
        );
    }
}

fn extract_hex_token(css: &str, name: &str) -> (u8, u8, u8) {
    let needle = format!("{name}: #");
    let start = css
        .find(&needle)
        .unwrap_or_else(|| panic!("token {name} not found in tokens.css"))
        + needle.len();
    let hex = css[start..].split(';').next().unwrap().trim();
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).unwrap() * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).unwrap() * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).unwrap() * 17;
            (r, g, b)
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).unwrap();
            let g = u8::from_str_radix(&hex[2..4], 16).unwrap();
            let b = u8::from_str_radix(&hex[4..6], 16).unwrap();
            (r, g, b)
        }
        _ => panic!("unexpected hex color for {name}: #{hex}"),
    }
}

fn relative_luminance((r, g, b): (u8, u8, u8)) -> f64 {
    let linear = |channel: u8| {
        let s = f64::from(channel) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}
