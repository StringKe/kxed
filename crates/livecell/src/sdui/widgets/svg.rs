//! inline SVG 基元与数值格式化。SVG 属性只接受这里格式化过的有限小数：`NaN` 与 `Infinity` 写进 viewBox、points 或 d 会让整张图静默消失，服务端也看不出异常。

use crate::sdui::HtmlBuffer;

/// 坐标绝对值上限。viewBox 只有几百个单位，超过这个量级已经不是可读图形，夹住它比让浏览器解析一个天文数字更可预期。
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

/// 刻度文本。数量级过大或过小时用科学计数，否则一条刻度会撑满整个绘图区。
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

/// 写入 SVG 根元素开始标签（`xmlns`、`viewBox`、`preserveAspectRatio` 与调用方追加的 class/aria）。
pub fn write_root_open(
    buf: &mut HtmlBuffer,
    width: f64,
    height: f64,
    preserve: &str,
    class: &str,
) {
    buf.push_static("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 ");
    buf.push_attr_escaped(&svg_number(width));
    buf.push_static(" ");
    buf.push_attr_escaped(&svg_number(height));
    buf.push_static("\" preserveAspectRatio=\"");
    buf.push_attr_escaped(preserve);
    buf.push_static("\" class=\"");
    buf.push_attr_escaped(class);
    buf.push_static("\" aria-hidden=\"true\">");
}

/// 负宽高在 SVG 里是错误值，整个元素会被丢弃；调用方算出的方向已经归一，这里只兜底。
pub fn write_rect(buf: &mut HtmlBuffer, x: f64, y: f64, width: f64, height: f64, class: &str) {
    buf.push_static("<rect x=\"");
    buf.push_attr_escaped(&svg_number(x));
    buf.push_static("\" y=\"");
    buf.push_attr_escaped(&svg_number(y));
    buf.push_static("\" width=\"");
    buf.push_attr_escaped(&svg_number(width.max(0.0)));
    buf.push_static("\" height=\"");
    buf.push_attr_escaped(&svg_number(height.max(0.0)));
    buf.push_static("\" class=\"");
    buf.push_attr_escaped(class);
    buf.push_static("\"></rect>");
}

pub fn write_circle(buf: &mut HtmlBuffer, cx: f64, cy: f64, radius: f64, style: &str) {
    buf.push_static("<circle cx=\"");
    buf.push_attr_escaped(&svg_number(cx));
    buf.push_static("\" cy=\"");
    buf.push_attr_escaped(&svg_number(cy));
    buf.push_static("\" r=\"");
    buf.push_attr_escaped(&svg_number(radius.max(0.0)));
    buf.push_static("\" style=\"");
    buf.push_attr_escaped(style);
    buf.push_static("\"></circle>");
}

pub fn write_polyline(buf: &mut HtmlBuffer, points: &[(f64, f64)]) {
    buf.push_static("<polyline points=\"");
    buf.push_attr_escaped(&points_attr(points));
    buf.push_static("\" fill=\"none\" stroke=\"currentcolor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" vector-effect=\"non-scaling-stroke\"></polyline>");
}

pub fn write_path(buf: &mut HtmlBuffer, commands: &str, class: &str) {
    buf.push_static("<path class=\"");
    buf.push_attr_escaped(class);
    buf.push_static("\" d=\"");
    buf.push_attr_escaped(commands);
    buf.push_static("\"></path>");
}

pub fn points_attr(points: &[(f64, f64)]) -> String {
    points
        .iter()
        .map(|(x, y)| format!("{},{}", svg_number(*x), svg_number(*y)))
        .collect::<Vec<_>>()
        .join(" ")
}
