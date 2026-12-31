//! 浮层组件：Drawer、Popconfirm、Popover、HoverCard、Tooltip 与 Affix。浮层内容全部由服务端预先渲染，浏览器只用 runtime 注册的 Alpine 组件管开合与焦点；需要服务端知道的开合（Drawer）写进 field store。

mod affix;
mod drawer;
mod hover_card;
mod popconfirm;
mod popover;
#[cfg(test)]
mod tests;
mod tooltip;
mod tooltip_inline;

pub use affix::{Affix, AffixPosition};
pub use drawer::{DRAWER_FIELD_ROOT, Drawer, DrawerPlacement, DrawerToggle, drawer_field};
pub(crate) use drawer::{mark_open, write_state_input};
pub use hover_card::HoverCard;
pub use popconfirm::Popconfirm;
#[cfg(feature = "fly")]
pub(crate) use popconfirm::popconfirm_panel;
pub use popover::Popover;
pub use tooltip::Tooltip;
pub(crate) use tooltip::{hashed_key, help_mark, tooltip_id};

use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use std::time::Duration;

/// Modal 与 Drawer 共用的宽度阶梯：380、440、620、780 与占满。取值写进 `data-kxed-overlay-size`，不与控件档位共用属性，容器宽度因此不改其中控件的高度；默认 `Md` 不写，长度只在 engine 的 actions.css 定义一处。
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
    pub const DATA: &'static str = "kxed-overlay-size";

    /// `data-kxed-overlay-size` 的取值，与 `Size::data_value` 同规则。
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

impl<F> IntoClosure<OverlaySize> for F
where
    F: Fn(&ClosureCtx<'_>) -> OverlaySize + Send + Sync + 'static,
{
    fn into_closure(self) -> Closure<OverlaySize> {
        Closure::new(self)
    }
}

/// Tooltip 与 HoverCard 的 `x-data`：只写显式设置的延时（runtime 读毫秒），其余由 runtime 读 `--kxed-delay-tooltip-*`（Tooltip）或 `--kxed-delay-hover-*`（HoverCard），主题改 token 就能统一调整。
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

/// 关键帧动效的开合过渡：Alpine `x-transition` 的 class 写法，CSP 构建可用。进入与离开各一个 motion.css 的 `kxed-motion-<keyframe>-*` class，起止态由关键帧自己给出，因此没有阶段 class。
/// 组件逐项写成属性；Modal 与 Drawer 靠 CSS transition 的隐藏态开合，各自另有阶段表。
pub(crate) type Transition = [(&'static str, &'static str); 2];

/// 菜单类面板：Menu、ActionGroup 菜单、日历面板、LightFilter 与账户顶栏面板的淡入淡出；下拉列表面板没有开合过渡。
pub(crate) const DROPDOWN_TRANSITION: Transition = [
    ("x-transition:enter", "kxed-motion-pop-enter"),
    ("x-transition:leave", "kxed-motion-pop-leave"),
];

/// 锚点浮层：Popover、Popconfirm、HoverCard 与 Tooltip，与菜单类面板同一对 class，Tooltip 在 overlay.css 里更快一档。
pub(crate) const ANCHORED_TRANSITION: Transition = DROPDOWN_TRANSITION;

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
pub(crate) fn overlay_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/overlay.css")
}

pub(crate) fn drawer_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/drawer.css")
}

/// 把 key 规整成 field path 段、DOM id 与 Alpine 字符串字面量三处都安全的标识符。纯数字段会被 store 当成数组下标，整个 `$drawer` 因此被建成数组，所以补一个前缀。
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
    // 非 ASCII 字符都换成了 `_`，字数相同的中文标题靠原文哈希区分。
    if !raw.is_ascii() {
        return format!("{token}_{}", hashed_key(raw));
    }
    token
}
