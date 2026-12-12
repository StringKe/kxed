//! 月历与时间选择器的装饰图标：统一委托 `sdui::icons` 的 Lucide 24×24 线性图标包。

use crate::sdui::{icons, PreEscaped};

pub(in crate::sdui::fields::native) fn open() -> PreEscaped<String> {
    icons::calendar()
}

pub(in crate::sdui::fields::native) fn clock() -> PreEscaped<String> {
    icons::clock()
}

/// 翻页箭头：往回翻朝左，往后翻朝右。
pub(in crate::sdui::fields::native) fn step(backward: bool) -> PreEscaped<String> {
    if backward {
        icons::chevron_left()
    } else {
        icons::chevron_right()
    }
}
