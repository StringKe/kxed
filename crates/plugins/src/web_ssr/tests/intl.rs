use super::diagnostics::request;
use crate::web_ssr::{SsrRenderConfig, SsrRenderer};
use serde_json::json;

async fn evaluate(body: &str) -> serde_json::Value {
    let bundle = format!(
        "const error = (run) => {{ try {{ return run() }} catch (err) {{ return err.name }} }};\n\
         export function render() {{ return {{ html: JSON.stringify({body}) }} }}"
    );
    let renderer = SsrRenderer::new(SsrRenderConfig::default().with_pool_size(1))
        .await
        .expect("renderer");
    let template = renderer.compile(&bundle).await.expect("compile");
    let result = template.render(request()).await.expect("render");
    renderer.shutdown().await;
    serde_json::from_str(&result.html).expect("JSON html")
}

/// 期望值取自 Node 24 的同名调用。
#[tokio::test]
async fn sandbox_intl_matches_the_browser_for_plurals_numbers_and_dates() {
    let actual = evaluate(
        r#"{
            canonical: Intl.getCanonicalLocales(["EN-us", "hi-in"]),
            plurals: ["en", "hi-IN", "or-IN", "pa-IN", "ar"].map((tag) => [0, 1, 1.5, 2, 3].map((n) => new Intl.PluralRules(tag).select(n)).join()),
            ordinal: [1, 2, 3, 4].map((n) => new Intl.PluralRules("en", { type: "ordinal" }).select(n)).join(),
            decimals: new Intl.PluralRules("en", { minimumFractionDigits: 1 }).select(1),
            numbers: [
                new Intl.NumberFormat("hi-IN").format(1234567.8915),
                new Intl.NumberFormat("de", { minimumFractionDigits: 2, maximumFractionDigits: 2 }).format(1234.5),
                new Intl.NumberFormat(["xx", "en"], { useGrouping: false }).format(1234),
                new Intl.NumberFormat("en-US", { style: "currency", currency: "usd" }).format(1234.5),
            ],
            dates: [
                new Intl.DateTimeFormat("en", { dateStyle: "medium", timeZone: "UTC" }).format(0),
                new Intl.DateTimeFormat("en-US", { timeZone: "Asia/Dubai", year: "numeric", month: "2-digit", day: "2-digit" }).format(new Date(0)),
            ],
        }"#,
    )
    .await;
    assert_eq!(
        actual,
        json!({
            "canonical": ["en-US", "hi-IN"],
            "plurals": [
                "other,one,other,other,other",
                "one,one,other,other,other",
                "other,one,other,other,other",
                "one,one,other,other,other",
                "zero,one,other,two,few",
            ],
            "ordinal": "one,two,few,other",
            "decimals": "other",
            "numbers": ["12,34,567.892", "1.234,50", "1234", "$1,234.50"],
            "dates": ["Jan 1, 1970", "01/01/1970"],
        })
    );
}

#[tokio::test]
async fn sandbox_intl_refuses_what_it_cannot_format_like_the_browser() {
    let actual = evaluate(
        r#"[
            error(() => new Intl.NumberFormat("en", { notation: "compact" })),
            error(() => new Intl.NumberFormat("en", { style: "percent" })),
            error(() => new Intl.NumberFormat("en", { style: "currency", currency: "US" })),
            error(() => new Intl.PluralRules("not a tag")),
            error(() => Intl.getCanonicalLocales("en_US")),
        ]"#,
    )
    .await;
    assert_eq!(
        actual,
        json!([
            "RangeError",
            "RangeError",
            "RangeError",
            "RangeError",
            "RangeError"
        ])
    );
}

#[tokio::test]
async fn a_page_polyfill_keeps_its_own_intl_member() {
    let actual = evaluate(
        r#"(() => {
            Intl.NumberFormat = class { format() { return "own" } };
            return [new Intl.PluralRules("en").select(1), new Intl.NumberFormat("en").format(1)];
        })()"#,
    )
    .await;
    assert_eq!(actual, json!(["one", "own"]));
}

/// 期望值取自 Node 24 的同名调用。
#[tokio::test]
async fn sandbox_intl_can_pin_latin_digits() {
    let actual = evaluate(
        r#"[
            ["as-IN", "mr-IN", "ur-IN"].map((tag) => new Intl.NumberFormat(tag).format(1234)),
            ["as-IN", "mr-IN", "ur-IN"].map((tag) => new Intl.NumberFormat(tag, { numberingSystem: "latn" }).format(1234)),
            new Intl.NumberFormat("mr-IN", { style: "currency", currency: "INR", numberingSystem: "latn" }).format(1234.5),
            new Intl.DateTimeFormat("mr-IN", { dateStyle: "short", timeZone: "UTC", numberingSystem: "latn" }).format(0),
            error(() => new Intl.NumberFormat("en", { numberingSystem: "deva" })),
        ]"#,
    )
    .await;
    assert_eq!(
        actual,
        json!([
            ["১,২৩৪", "१,२३४", "۱٬۲۳۴"],
            ["1,234", "1,234", "1,234"],
            "₹1,234.50",
            "1/1/70",
            "RangeError",
        ])
    );
}
