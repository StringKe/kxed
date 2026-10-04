//! 浮层组件：Drawer、Popconfirm、Popover、HoverCard、Tooltip 与 Affix。浮层内容全部由服务端
//! 预先渲染，浏览器只用 runtime 注册的 Alpine 组件管开合与焦点；需要服务端知道的开合（Drawer）写进 field store。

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
