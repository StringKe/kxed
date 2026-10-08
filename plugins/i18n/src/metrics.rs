use kxed_i18n::I18n;
use std::fmt::Write as _;

const FAMILY: &str = "kxed_i18n_missing_total";

/// `/metrics` 片段：按请求语言统计回退到 key 本身的次数。plugin 未注册时传 `None`，family 仍输出 HELP 与 TYPE，时间序列不因注册与否消失。
pub fn render_metrics(i18n: Option<&I18n>) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# HELP {FAMILY} HTTP message keys answered as the key itself because no catalog defines them, by requested locale."
    );
    let _ = writeln!(out, "# TYPE {FAMILY} counter");
    for (locale, count) in i18n
        .map(|i18n| i18n.catalog().missing_total())
        .unwrap_or_default()
    {
        let _ = writeln!(out, "{FAMILY}{{locale=\"{locale}\"}} {count}");
    }
    out
}
