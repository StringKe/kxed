//! 密码显示键：SDUI 的 `revealable` 与账户页原生输入共用同一个部件，切换机制（Alpine 或 data 属性）由调用方追加到按钮上。
//! 默认可聚焦（不写 `tabindex`），对应 Mantine PasswordInput 的 `visibilityToggleFocusable=true`，Mantine 自己的默认是 `-1`。

use crate::sdui::PreEscaped;
use crate::sdui::actions::{ActionIcon, Button};
use crate::sdui::icons;
use crate::sdui::schema::{ClosureCtx, Color, SchemaComponent};

/// 两个眼睛图标同时放进按钮，由 `aria-pressed` 的 CSS 规则只显示其一。
pub(crate) fn button(show_label: &str) -> Button {
    let eyes = format!(
        "{}{}",
        icons::eye_with_class("kxed-icon-eye").0,
        icons::eye_off_with_class("kxed-icon-eye-off").0
    );
    ActionIcon::make(show_label.to_string(), PreEscaped(eyes))
        .subtle()
        .color(Color::Gray)
        .class("kxed-reveal-toggle")
        .extra_attribute("aria-pressed", "false")
        .extra_attribute("title", show_label)
}

pub(crate) fn html(button: &Button) -> String {
    crate::sdui::render_to_string(|sink| button.render_schema(&ClosureCtx::empty(), sink))
}
