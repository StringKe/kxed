//! 月历与时间选择器的装饰图标：线性 SVG 随 `currentColor` 着色，可访问名由所在按钮的 `aria-label` 给出。

use crate::sdui::Html;

const FRAME: &str = "viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"";

pub(in crate::sdui::fields::native) fn open() -> Html {
    Html::dangerously_from_raw(format!(
        "<svg {FRAME}><rect x=\"3\" y=\"5\" width=\"18\" height=\"16\" rx=\"2\"/><path d=\"M16 3v4M8 3v4M3 11h18\"/></svg>"
    ))
}

pub(in crate::sdui::fields::native) fn clock() -> Html {
    Html::dangerously_from_raw(format!(
        "<svg {FRAME}><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 7v5l3 2\"/></svg>"
    ))
}

/// 翻页箭头：往回翻朝左，往后翻朝右。
pub(in crate::sdui::fields::native) fn step(backward: bool) -> Html {
    let path = if backward {
        "M15 6l-6 6 6 6"
    } else {
        "M9 6l6 6-6 6"
    };
    Html::dangerously_from_raw(format!("<svg {FRAME}><path d=\"{path}\"/></svg>"))
}
