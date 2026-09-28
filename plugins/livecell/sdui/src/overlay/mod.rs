//! 浮层组件：Drawer、Popconfirm、Popover、HoverCard、Tooltip 与 Affix。浮层内容全部由服务端
//! 预先渲染，浏览器只用 Alpine 管开合与焦点；需要服务端知道的开合（Drawer）写进 field store。

mod affix;
mod drawer;
mod hover_card;
mod popconfirm;
mod popover;
#[cfg(test)]
mod tests;
mod tooltip;

pub use affix::{Affix, AffixPosition};
pub use drawer::{
    drawer_field, Drawer, DrawerPlacement, DrawerSize, DrawerToggle, DRAWER_FIELD_ROOT,
};
pub use hover_card::HoverCard;
pub use popconfirm::Popconfirm;
pub use popover::Popover;
pub use tooltip::Tooltip;

/// 浮层面板相对锚点的方向。取值写进 `data-placement`，定位全部由 overlay.css 完成。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverlayPlacement {
    #[default]
    Bottom,
    Top,
    Start,
    End,
}

impl OverlayPlacement {
    pub const fn token(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Top => "top",
            Self::Start => "start",
            Self::End => "end",
        }
    }
}

/// 浮层样式表。`Assets` 按内容哈希去重，同页多个浮层只发一份。
pub(crate) fn overlay_style() -> crate::Style {
    crate::style!(file: "assets/overlay.css")
}

/// 把 key 规整成 field path 段、DOM id 与 Alpine 字符串字面量三处都安全的标识符。
/// 纯数字段会被 store 当成数组下标，整个 `$drawer` 因此被建成数组，所以补一个前缀。
pub(crate) fn state_key(raw: &str, fallback: &'static str) -> String {
    let token: String = raw
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if token.is_empty() {
        return fallback.to_string();
    }
    if token.bytes().all(|byte| byte.is_ascii_digit()) {
        return format!("_{token}");
    }
    token
}

/// 可聚焦元素选择器。隐藏的 input 与 `tabindex="-1"` 不在 Tab 序列里，陷阱也不能把焦点送过去。
const FOCUSABLE: &str = "a[href],button:not([disabled]),textarea:not([disabled]),input:not([disabled]):not([type=hidden]),select:not([disabled]),[tabindex]:not([tabindex=\"-1\"])";

/// 事件起点的最近对话框就是本面板时才处理按键。嵌套浮层的 keydown 会一路冒泡，
/// 不做这层判定时内层的 Escape 会连外层一起关掉，Tab 会被两层陷阱各移一次。
pub(crate) fn owns_event(panel_ref: &str) -> String {
    format!("$event.target.closest('[role=dialog],[role=alertdialog]') === $refs.{panel_ref}")
}

/// Tab 焦点陷阱：面板内可见的可聚焦元素首尾相接。收起的嵌套浮层按 `getClientRects` 过滤掉。
pub(crate) fn focus_trap(panel_ref: &str) -> String {
    format!(
        "if ({owns}) {{ $event.preventDefault(); const items=[...$refs.{panel_ref}.querySelectorAll('{FOCUSABLE}')].filter((item) => item.getClientRects().length); if (items.length) {{ const at=items.indexOf(document.activeElement); const next=$event.shiftKey ? (at<=0 ? items.length-1 : at-1) : (at<0||at===items.length-1 ? 0 : at+1); items[next].focus() }} }}",
        owns = owns_event(panel_ref),
    )
}

/// 面板内第一个可聚焦元素，没有时回落到面板本身。打开非模态浮层时键盘用户据此落进内容。
pub(crate) fn focus_first(panel_ref: &str) -> String {
    format!("$nextTick(() => {{ const panel=$refs.{panel_ref}; const first=[...panel.querySelectorAll('{FOCUSABLE}')].find((item) => item.getClientRects().length); (first || panel).focus() }})")
}
