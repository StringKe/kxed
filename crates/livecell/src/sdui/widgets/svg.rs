//! inline SVG 基元与数值格式化。SVG 属性只接受这里格式化过的有限小数：`NaN` 与 `Infinity` 写进 viewBox、points 或 d 会让整张图静默消失，服务端也看不出异常。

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

pub fn points_attr(points: &[(f64, f64)]) -> String {
    points
        .iter()
        .map(|(x, y)| format!("{},{}", svg_number(*x), svg_number(*y)))
        .collect::<Vec<_>>()
        .join(" ")
}
