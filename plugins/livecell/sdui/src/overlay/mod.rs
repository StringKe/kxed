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
pub use drawer::{drawer_field, Drawer, DrawerPlacement, DrawerToggle, DRAWER_FIELD_ROOT};
pub use hover_card::HoverCard;
pub use popconfirm::Popconfirm;
pub use popover::Popover;
pub use tooltip::Tooltip;

use std::time::Duration;

/// Modal 与 Drawer 共用的宽度阶梯：380、440、620、780 与占满。取值写进 `data-kxed-size`，
/// 默认 `Md` 不写属性，长度只在 engine 的 actions.css 定义一处。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverlaySize {
    Sm,
    #[default]
    Md,
    Lg,
    Xl,
    Full,
}

impl OverlaySize {
    /// `data-kxed-size` 的取值，与 `Size::data_value` 同名同规则。
    pub const fn data_value(self) -> Option<&'static str> {
        match self {
            Self::Sm => Some("sm"),
            Self::Md => None,
            Self::Lg => Some("lg"),
            Self::Xl => Some("xl"),
            Self::Full => Some("full"),
        }
    }
}

/// Tooltip 与 HoverCard 的 `x-data`：只写显式设置的延时（runtime 读毫秒），其余由 runtime 读
/// `--kxed-delay-hover-open/close`，主题改 token 就能统一调整。
pub(crate) fn hover_data(open_delay: Option<Duration>, close_delay: Option<Duration>) -> String {
    let options: Vec<String> = [("openDelay", open_delay), ("closeDelay", close_delay)]
        .into_iter()
        .filter_map(|(name, delay)| delay.map(|delay| format!("{name}: {}", delay.as_millis())))
        .collect();
    if options.is_empty() {
        "kxedHover()".to_owned()
    } else {
        format!("kxedHover({{{}}})", options.join(", "))
    }
}

/// 开合过渡写成 Alpine `x-transition` 的 class 写法，CSP 构建可用。进入与离开成对，
/// 阶段 class 由 motion.css 的 `kxed-motion-<keyframe>-*` 或组件样式定义。
pub(crate) type Transition = [(&'static str, &'static str); 6];

/// 下拉类面板：Menu、ActionGroup 菜单与字段下拉共用的 slide 一对。
pub(crate) const DROPDOWN_TRANSITION: Transition = [
    ("x-transition:enter", "kxed-motion-slide-enter"),
    ("x-transition:enter-start", "kxed-motion-slide-enter-start"),
    ("x-transition:enter-end", "kxed-motion-slide-enter-end"),
    ("x-transition:leave", "kxed-motion-slide-leave"),
    ("x-transition:leave-start", "kxed-motion-slide-leave-start"),
    ("x-transition:leave-end", "kxed-motion-slide-leave-end"),
];

/// 锚点浮层：Popover、Popconfirm 与 HoverCard 的 zoom 一对。
pub(crate) const ANCHORED_TRANSITION: Transition = [
    ("x-transition:enter", "kxed-motion-zoom-enter"),
    ("x-transition:enter-start", "kxed-motion-zoom-enter-start"),
    ("x-transition:enter-end", "kxed-motion-zoom-enter-end"),
    ("x-transition:leave", "kxed-motion-zoom-leave"),
    ("x-transition:leave-start", "kxed-motion-zoom-leave-start"),
    ("x-transition:leave-end", "kxed-motion-zoom-leave-end"),
];

/// Tooltip 进入时缩放，离开只淡出。
pub(crate) const TOOLTIP_TRANSITION: Transition = [
    ("x-transition:enter", "kxed-motion-zoom-enter"),
    ("x-transition:enter-start", "kxed-motion-zoom-enter-start"),
    ("x-transition:enter-end", "kxed-motion-zoom-enter-end"),
    ("x-transition:leave", "kxed-motion-fade-leave"),
    ("x-transition:leave-start", "kxed-motion-fade-leave-start"),
    ("x-transition:leave-end", "kxed-motion-fade-leave-end"),
];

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

pub(crate) fn drawer_style() -> crate::Style {
    crate::style!(file: "assets/drawer.css")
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
