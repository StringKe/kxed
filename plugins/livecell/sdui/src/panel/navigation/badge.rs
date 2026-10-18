//! 导航 badge。同步 badge 在 render 时求值；延迟 badge 首屏只出一个带稳定 id 的空壳，
//! 数字随后由推送端用 `Effect::Morph` 补上，首屏因此不必等一串计数查询。

use crate::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure, SchemaComponent};
use crate::{Html, HtmlSpan, ToHtml, Tooltip};

/// 延迟 badge 的 morph target 前缀。浏览器按 `lc-<target>` 找元素，
/// 前缀让导航 badge 与页面里其他 morph 目标不会撞名。
const BADGE_TARGET_PREFIX: &str = "nav-badge-";

#[derive(Clone)]
pub struct NavigationBadge {
    value: Option<Closure<String>>,
    color: Closure<Color>,
    tooltip: Option<Closure<String>>,
}

impl NavigationBadge {
    /// 同步 badge：值在 render 时求出，适合已经在组件状态里的计数。
    pub fn make(value: impl IntoClosure<String>) -> Self {
        Self {
            value: Some(value.into_closure()),
            color: Closure::value(Color::Primary),
            tooltip: None,
        }
    }

    /// 延迟 badge：首屏渲染空壳，数值由推送端补。
    /// 每次导航都同步算全部计数会把首屏拖成最慢的那条查询，这条路径把它挪出关键路径。
    pub fn deferred() -> Self {
        Self {
            value: None,
            color: Closure::value(Color::Primary),
            tooltip: None,
        }
    }

    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = color.into_closure();
        self
    }

    pub fn tooltip(mut self, tooltip: impl IntoClosure<String>) -> Self {
        self.tooltip = Some(tooltip.into_closure());
        self
    }

    pub fn is_deferred(&self) -> bool {
        self.value.is_none()
    }

    /// 同步徽章此刻的文字，写进折叠侧栏的名称说明；延迟徽章的数字由 morph 补上，说明里不带。
    pub(crate) fn text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        let text = self.value.as_ref()?.get(ctx);
        (!text.is_empty()).then_some(text)
    }

    /// 渲染成挂在条目上的元素。同步 badge 求值为空串时不产出节点，
    /// 延迟 badge 无论如何都要留下空壳，否则推送端找不到 morph 目标。
    /// 说明与其他纯图标控件一样走 SDUI Tooltip；morph 只替换带 id 的徽章本身，外层说明保留。
    pub(crate) fn render(&self, ctx: &ClosureCtx<'_>, key: &str) -> Option<Html> {
        let color = self.color.get(ctx);
        let badge = match &self.value {
            Some(value) => {
                let text = value.get(ctx);
                if text.is_empty() {
                    return None;
                }
                badge_element(None, &text, color).to_html()
            }
            None => badge_element(Some(key), "", color).to_html(),
        };
        Some(match &self.tooltip {
            Some(tooltip) => Tooltip::html(tooltip.get(ctx), badge)
                .key(format!("{BADGE_TARGET_PREFIX}{}", slug(key)))
                .render_schema(ctx),
            None => badge,
        })
    }
}

/// 延迟 badge 的 morph target。推送端用它定位首屏渲染出的空壳，
/// 例如 `ctx.morph(navigation_badge_target("orders"), navigation_badge_html(...))`。
pub fn navigation_badge_target(key: &str) -> String {
    format!("{BADGE_TARGET_PREFIX}{}", slug(key))
}

/// 推送端用的替换内容：与首屏空壳同 id、同 class，morph 之后只有文字变化。
/// 计数在 event 或 realtime 推送里算好再调用，render 仍然是同步的。
pub fn navigation_badge_html(key: &str, text: &str, color: Color) -> Html {
    badge_element(Some(key), text, color).to_html()
}

/// 几何与配色复用 Badge 的 filled sm 档，`kxed-nav-badge` 只承担侧栏折叠与空壳隐藏。
fn badge_element(key: Option<&str>, text: &str, color: Color) -> HtmlSpan {
    let mut badge = HtmlSpan::new()
        .class(ElementKind::NAV_BADGE.default_classes())
        .class("kxed-badge")
        .class(color.class())
        .data("variant", "filled")
        .data("kxed-size", "sm");
    if let Some(key) = key {
        let target = navigation_badge_target(key);
        badge = badge.id(format!("lc-{target}")).data("livecell-id", target);
    }
    if text.is_empty() {
        badge.aria("hidden", "true")
    } else {
        badge.child(Html::text(text))
    }
}

/// morph target 要能进 `getElementById` 与 `querySelector`，因此只留下
/// 字母、数字、连字符与下划线，其余字符统一折成连字符。
fn slug(key: &str) -> String {
    let mut output = String::with_capacity(key.len());
    for character in key.chars() {
        if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
            output.push(character);
        } else {
            output.push('-');
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::{navigation_badge_html, navigation_badge_target, NavigationBadge};
    use crate::schema::{ClosureCtx, Color};

    #[test]
    fn deferred_badges_render_an_empty_shell_that_the_push_side_can_morph() {
        let badge = NavigationBadge::deferred().color(Color::Danger);
        assert!(badge.is_deferred());
        let shell = badge
            .render(&ClosureCtx::empty(), "orders")
            .expect("deferred badge always renders a shell")
            .into_string();
        assert!(shell.contains("id=\"lc-nav-badge-orders\""));
        assert!(shell.contains("data-livecell-id=\"nav-badge-orders\""));
        assert!(shell.contains("kxed-color-danger"));

        let pushed = navigation_badge_html("orders", "12", Color::Danger).into_string();
        assert!(pushed.contains("id=\"lc-nav-badge-orders\""));
        assert!(pushed.contains(">12<"));
    }

    #[test]
    fn synchronous_badges_carry_no_morph_target_and_vanish_when_empty() {
        let rendered = NavigationBadge::make("3")
            .render(&ClosureCtx::empty(), "orders")
            .expect("non empty value renders")
            .into_string();
        assert!(!rendered.contains("data-livecell-id"));
        assert!(rendered.contains(">3<"));
        assert!(rendered.starts_with(
            "<span class=\"kxed-nav-badge kxed-badge kxed-color-primary\" data-kxed-size=\"sm\" data-variant=\"filled\""
        ));
        assert!(NavigationBadge::make("")
            .render(&ClosureCtx::empty(), "orders")
            .is_none());
    }

    #[test]
    fn badge_tooltips_use_the_sdui_tooltip_instead_of_a_native_title() {
        let rendered = NavigationBadge::deferred()
            .tooltip("Orders awaiting review")
            .render(&ClosureCtx::empty(), "orders")
            .expect("deferred badge always renders a shell")
            .into_string();
        assert!(!rendered.contains(" title="), "{rendered}");
        assert!(rendered.contains("role=\"tooltip\""), "{rendered}");
        assert!(rendered.contains(">Orders awaiting review<"), "{rendered}");
        assert!(
            rendered.contains("aria-describedby=\"kxed-tooltip-nav-badge-orders\""),
            "{rendered}"
        );
        assert!(
            rendered.contains("id=\"lc-nav-badge-orders\""),
            "{rendered}"
        );
    }

    #[test]
    fn targets_stay_selectable_after_unsafe_keys() {
        assert_eq!(navigation_badge_target("a b/c"), "nav-badge-a-b-c");
    }
}
