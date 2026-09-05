//! inline SVG 基元与数值格式化。SVG 属性只接受这里格式化过的有限小数：`NaN` 与
//! `Infinity` 写进 viewBox、points 或 d 会让整张图静默消失，服务端也看不出异常。

use crate::{Html, HtmlElement};

/// 坐标绝对值上限。viewBox 只有几百个单位，超过这个量级已经不是可读图形，
/// 夹住它比让浏览器解析一个天文数字更可预期。
const COORD_LIMIT: f64 = 1.0e6;

/// 把坐标写成最多两位小数的有限数。非有限值归零，属性里因此不会出现 NaN。
pub fn svg_number(value: f64) -> String {
    let bounded = if value.is_finite() {
        value.clamp(-COORD_LIMIT, COORD_LIMIT)
    } else {
        0.0
    };
    trim_zeros(format!("{bounded:.2}"))
}

/// 刻度文本。数量级过大或过小时改用科学计数，否则一条刻度会撑满整个绘图区。
pub fn tick_label(value: f64) -> String {
    if !value.is_finite() || value == 0.0 {
        return "0".to_string();
    }
    let magnitude = value.abs();
    if !(1.0e-3..1.0e6).contains(&magnitude) {
        return format!("{value:.2e}");
    }
    trim_zeros(format!("{value:.2}"))
}

fn trim_zeros(mut text: String) -> String {
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        text.clear();
        text.push('0');
    }
    text
}

/// SVG 根元素。宽高交给 CSS，尺寸信息全部在 viewBox 里，卡片缩放时图形等比跟随。
pub fn root(width: f64, height: f64, preserve: &str) -> HtmlElement {
    HtmlElement::new("svg")
        .attr("xmlns", "http://www.w3.org/2000/svg")
        .attr(
            "viewBox",
            format!("0 0 {} {}", svg_number(width), svg_number(height)),
        )
        .attr("preserveAspectRatio", preserve)
}

pub fn group() -> HtmlElement {
    HtmlElement::new("g")
}

/// 负宽高在 SVG 里是错误值，整个元素会被丢弃；调用方算出的方向已经归一，这里只兜底。
pub fn rect(x: f64, y: f64, width: f64, height: f64) -> HtmlElement {
    HtmlElement::new("rect")
        .attr("x", svg_number(x))
        .attr("y", svg_number(y))
        .attr("width", svg_number(width.max(0.0)))
        .attr("height", svg_number(height.max(0.0)))
}

pub fn line(x1: f64, y1: f64, x2: f64, y2: f64) -> HtmlElement {
    HtmlElement::new("line")
        .attr("x1", svg_number(x1))
        .attr("y1", svg_number(y1))
        .attr("x2", svg_number(x2))
        .attr("y2", svg_number(y2))
}

pub fn circle(cx: f64, cy: f64, radius: f64) -> HtmlElement {
    HtmlElement::new("circle")
        .attr("cx", svg_number(cx))
        .attr("cy", svg_number(cy))
        .attr("r", svg_number(radius.max(0.0)))
}

pub fn polyline(points: &[(f64, f64)]) -> HtmlElement {
    HtmlElement::new("polyline").attr("points", points_attr(points))
}

pub fn path(commands: impl Into<String>) -> HtmlElement {
    HtmlElement::new("path").attr("d", commands.into())
}

/// SVG 文本同样经 `Html::text` 转义，序列标签与刻度都可能来自记录内容。
pub fn text(x: f64, y: f64, anchor: &str, content: &str) -> HtmlElement {
    HtmlElement::new("text")
        .attr("x", svg_number(x))
        .attr("y", svg_number(y))
        .attr("text-anchor", anchor)
        .child(Html::text(content))
}

pub fn points_attr(points: &[(f64, f64)]) -> String {
    points
        .iter()
        .map(|(x, y)| format!("{},{}", svg_number(*x), svg_number(*y)))
        .collect::<Vec<_>>()
        .join(" ")
}
