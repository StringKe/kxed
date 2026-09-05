//! widget 的颜色来源。语义色映射到主题变量，自定义色经 `css_color` 白名单，
//! 两条路径都只产出固定形状的字符串，写进 inline style 因此不可注入。

use crate::schema::Color;
use crate::value::css_color;

/// 语义色对应的主题变量。`Gray` 没有独立变量，落在 muted 上。
pub fn color_variable(color: Color) -> &'static str {
    match color {
        Color::Primary => "var(--kxed-primary)",
        Color::Gray => "var(--kxed-muted)",
        Color::Success => "var(--kxed-success)",
        Color::Warning => "var(--kxed-warning)",
        Color::Danger => "var(--kxed-danger)",
    }
}

/// 自定义颜色。只有能安全写进 inline style 的值被接受，其余退回按序号取色。
pub fn custom_color(value: &str) -> Option<String> {
    css_color(value).map(str::to_string)
}

/// 把 `color:` 声明拼到已有声明后面。声明串来自固定字面量，颜色来自上面两条白名单。
pub fn with_color(declarations: &str, color: Option<&str>) -> Option<String> {
    let mut style = declarations.to_string();
    if let Some(color) = color {
        if !style.is_empty() {
            style.push(';');
        }
        style.push_str("color:");
        style.push_str(color);
    }
    (!style.is_empty()).then_some(style)
}
