use kxed_i18n::{I18n, Locale};
use std::fmt::Write as _;

const MISSING: &str = "kxed_i18n_missing_total";
const FORMAT_ERROR: &str = "kxed_i18n_format_error_total";

/// `/metrics` 片段：按请求语言统计回退到 key 本身的次数，按定义文案的语言统计 Fluent 格式化出错次数。plugin 未注册时传 `None`，family 仍输出 HELP 与 TYPE，时间序列不因注册与否消失。
pub fn render_metrics(i18n: Option<&I18n>) -> String {
    let mut out = String::new();
    family(
        &mut out,
        MISSING,
        "HTTP message keys answered as the key itself because no catalog defines them, by requested locale.",
        i18n.map(|i18n| i18n.catalog().missing_total()),
    );
    family(
        &mut out,
        FORMAT_ERROR,
        "HTTP messages that Fluent formatted with errors such as a missing argument or an unknown function, by the locale defining the message.",
        i18n.map(|i18n| i18n.catalog().format_error_total()),
    );
    out
}

fn family(out: &mut String, name: &str, help: &str, series: Option<Vec<(Locale, u64)>>) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} counter");
    for (locale, count) in series.unwrap_or_default() {
        let _ = writeln!(out, "{name}{{locale=\"{locale}\"}} {count}");
    }
}
