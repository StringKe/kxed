//! widget 的颜色来源。语义色映射到主题变量，自定义色经 `css_color` 白名单，两条路径都只产出固定形状的字符串，写进 inline style 因此不可注入。

use crate::sdui::schema::Color;
use crate::sdui::value::css_color;

/// 语义色对应的主题变量。取值由 `Color` 自己声明，因此产品用 `Color::custom` 注册的语义色不必在这里登记就能进 SVG 与 inline style。
pub fn color_variable(color: Color) -> &'static str {
    color.css_var()
}

/// 自定义颜色。只有能安全写进 inline style 的值被接受，其余退回按序号取色。
pub fn custom_color(value: &str) -> Option<String> {
    css_color(value).map(str::to_string)
}
