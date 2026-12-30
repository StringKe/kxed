//! `MoneyColumn`、`MoneyEntry` 零 `f64` 渲染、防 XSS 降级、跨币种汇总保护与 WCAG AA 对比度验证。

use crate::sdui::infolist::{Infolist, MoneyEntry, MultiMoneyEntry};
use crate::sdui::table::Record;
use crate::sdui::table::column::{
    ColumnAlign, MoneyColumn, MultiMoneyColumn, PreparedColumn, TableColumn,
};
use crate::sdui::{ClosureCtx, render_to_string};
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
fn money_scale_overrides_currency_decimals_in_cells_summaries_and_entries() {
    let usdt = Currency::from_static("USDT");
    let col = MoneyColumn::make("amount")
        .currency(usdt)
        .scale(6)
        .summarize();
    let html = render_column_cell(&col, json!({"amount": -1_234_567}));
    assert!(html.contains("-1.234567 USDT"), "{html}");

    let total = json!({"amount": 9_007_199_254_740_993i64});
    assert_eq!(
        col.column()
            .summary
            .as_ref()
            .unwrap()
            .get(&ClosureCtx::empty().for_record(&total)),
        "9,007,199,254.740993 USDT"
    );

    let whole = MoneyColumn::make("amount").currency(usdt).scale(0);
    let html = render_column_cell(&whole, json!({"amount": 1500}));
    assert!(html.contains("1,500 USDT"), "{html}");

    let html = Infolist::make(json!({"amount": "12.000001"}))
        .entry(
            MoneyEntry::make("amount")
                .currency(usdt)
                .major_units()
                .scale(6),
        )
        .render_to_string();
    assert!(html.contains("12.000001 USDT"), "{html}");
}

#[test]
fn registered_currency_decimals_reach_money_columns() {
    // 声明是进程级的：只用本用例独占的自定义币种码。
    Currency::from_static("LCSIXDP").register_decimals(6);
    let col = MoneyColumn::make("amount").currency_field("currency");
    let six = render_column_cell(&col, json!({"amount": 1, "currency": "LCSIXDP"}));
    assert!(six.contains("LCSIXDP 0.000001"), "{six}");
    let two = render_column_cell(&col, json!({"amount": 1, "currency": "USD"}));
    assert!(two.contains("$0.01"), "{two}");

    let multi = MultiMoneyColumn::make("balances").summarize();
    let totals = json!({"balances": {"LCSIXDP": 2_500_000, "JPY": 1500}});
    assert_eq!(
        multi
            .column()
            .summary
            .as_ref()
            .unwrap()
            .get(&ClosureCtx::empty().for_record(&totals)),
        "¥1,500 / LCSIXDP 2.500000"
    );
}

#[test]
fn money_column_renders_tabular_right_aligned_static_and_dynamic_currencies() {
    let col = MoneyColumn::make("amount").currency(Currency::from_static("USD"));
    assert_eq!(col.column().align, ColumnAlign::End);
    let html = render_column_cell(&col, json!({"amount": 123456}));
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

    // 全量 ISO 4217（含 0/2/3 位小数）与合法自定义币种均保留币种标识，不退化成裸数字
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

    // 未知币种含 XSS 载荷：不 raw 拼接，安全降级并标记未知币种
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
    assert!(html.contains("kxed-money-value"), "{html}");
}

#[test]
fn money_column_and_entry_support_zero_placeholder() {
    let col = MoneyColumn::make("amount")
        .currency(Currency::from_static("USD"))
        .pnl()
        .zero_placeholder("—")
        .summarize();
    let zero_html = crate::sdui::strip_kx_anchors(&render_column_cell(&col, json!({"amount": 0})));
    assert!(zero_html.contains(">—</span>"), "{zero_html}");
    assert!(
        zero_html.contains("data-kxed-money-zero-placeholder=\"true\""),
        "{zero_html}"
    );
    assert!(zero_html.contains("kxed-money-zero"), "{zero_html}");
    assert!(!zero_html.contains("$0.00"), "{zero_html}");

    let non_zero_html = render_column_cell(&col, json!({"amount": 500}));
    assert!(non_zero_html.contains("+$5.00"), "{non_zero_html}");
    assert!(
        !non_zero_html.contains("data-kxed-money-zero-placeholder"),
        "{non_zero_html}"
    );

    let base = ClosureCtx::empty();
    let zero_summary = json!({"amount": 0});
    assert_eq!(
        col.column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&zero_summary)),
        "—"
    );

    let entry_html = crate::sdui::strip_kx_anchors(
        &Infolist::make(json!({"zero_amt": "0.00", "pos_amt": "12.50"}))
            .entry(
                MoneyEntry::make("zero_amt")
                    .currency(Currency::from_static("USD"))
                    .major_units()
                    .zero_placeholder("-"),
            )
            .entry(
                MoneyEntry::make("pos_amt")
                    .currency(Currency::from_static("USD"))
                    .major_units()
                    .zero_placeholder("-"),
            )
            .render_to_string(),
    );
    assert!(
        entry_html.contains("data-kxed-money-zero-placeholder=\"true\"")
            && entry_html.contains(">-</span>"),
        "{entry_html}"
    );
    assert!(entry_html.contains("$12.50"), "{entry_html}");
}

#[test]
fn multi_money_column_and_entry_format_each_currency_independently_without_mixing() {
    let col = MultiMoneyColumn::make("balances").summarize();
    assert_eq!(col.column().align, ColumnAlign::End);

    let record = Record::new(
        "r1",
        json!({
            "balances": {
                "INR": 12000,
                "USD": 500,
            }
        }),
    );
    let base = ClosureCtx::empty();
    let ctx = base.for_record(record.value());
    let prepared = PreparedColumn::new(col.column(), ctx, &record, "$table.wallets");
    let html = render_to_string(|sink| col.cell(&prepared, sink));

    assert!(html.contains("class=\"kxed-multi-money\""), "{html}");
    // 读屏与复制按币种分开：列表项之间留一个空格
    let plain = crate::sdui::strip_kx_anchors(&html);
    assert!(
        plain.contains("role=\"list\"") && plain.matches("role=\"listitem\"").count() == 2,
        "{plain}"
    );
    assert!(plain.contains("</span> <span"), "{plain}");
    assert!(
        html.contains("data-kxed-currency=\"INR\"") && html.contains("₹120.00"),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-currency=\"USD\"") && html.contains("$5.00"),
        "{html}"
    );
    // 绝不跨币种相加（12000 + 500 = 12500 -> 125.00 绝不能出现）
    assert!(!html.contains("125.00"), "{html}");

    // 汇总行同样按币种分别格式化并用 " / " 连接
    let summary_record = json!({"balances": {"INR": 36000, "USD": 1500}});
    assert_eq!(
        col.column()
            .summary
            .as_ref()
            .unwrap()
            .get(&base.for_record(&summary_record)),
        "₹360.00 / $15.00"
    );

    // 盈亏语义、without_zero、stacked 与 XSS 恶意币种键安全降级
    let pnl_col = MultiMoneyColumn::make("pnl").pnl().without_zero().stacked();
    let pnl_record = Record::new(
        "r2",
        json!({
            "pnl": {
                "USD": 2500,
                "BRL": -1000,
                "INR": 0,
                "<script>": 900,
            }
        }),
    );
    let pnl_ctx = base.for_record(pnl_record.value());
    let pnl_prepared = PreparedColumn::new(pnl_col.column(), pnl_ctx, &pnl_record, "$table.pnl");
    let pnl_html = render_to_string(|sink| pnl_col.cell(&pnl_prepared, sink));

    assert!(pnl_html.contains("data-stacked=\"true\""), "{pnl_html}");
    assert!(pnl_html.contains("+$25.00"), "{pnl_html}");
    assert!(pnl_html.contains("-R$10.00"), "{pnl_html}");
    assert!(
        !pnl_html.contains("data-kxed-currency=\"INR\""),
        "{pnl_html}"
    );
    assert!(!pnl_html.contains("<script>"), "{pnl_html}");
    assert!(
        pnl_html.contains("data-kxed-money-unknown-currency=\"true\""),
        "{pnl_html}"
    );

    // 空映射走 placeholder
    let empty_record = Record::new("r3", json!({"balances": {}}));
    let empty_ctx = base.for_record(empty_record.value());
    let empty_prepared = PreparedColumn::new(col.column(), empty_ctx, &empty_record, "$table.w");
    let empty_html = render_to_string(|sink| col.cell(&empty_prepared, sink));
    assert!(!empty_html.contains("kxed-multi-money"), "{empty_html}");

    // MultiMoneyEntry 详情条目对齐
    let entry_html = crate::sdui::strip_kx_anchors(
        &Infolist::make(json!({
            "wallets": {"INR": 12000, "USD": 500, "EUR": 0},
            "empty_wallets": {},
        }))
        .entry(
            MultiMoneyEntry::make("wallets")
                .with_code()
                .zero_placeholder("—"),
        )
        .entry(MultiMoneyEntry::make("empty_wallets").placeholder("暂无余额"))
        .render_to_string(),
    );

    assert!(
        entry_html.contains("data-infolist=\"true\""),
        "{entry_html}"
    );
    assert!(entry_html.contains("INR 120.00"), "{entry_html}");
    assert!(entry_html.contains("USD 5.00"), "{entry_html}");
    assert!(
        entry_html.contains("data-kxed-currency=\"EUR\"") && entry_html.contains(">—</span>"),
        "{entry_html}"
    );
    assert!(entry_html.contains("暂无余额"), "{entry_html}");
}
