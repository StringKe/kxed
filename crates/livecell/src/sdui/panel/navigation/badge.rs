//! 导航 badge。同步 badge 在 render 时求值；延迟 badge 首屏只出一个带稳定 id 的空壳，数字随后由推送端用 `Effect::Morph` 补上，首屏因此不必等一串计数查询。

use crate::sdui::i18n::{MessageArg, PageLanguage};
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::{
    render_to_string, view, AttrBag, AttrBagExt, PreEscaped, RenderSink, RenderSsr, Tooltip,
};

/// 延迟 badge 的 morph target 前缀。浏览器按 `lc-<target>` 找元素，前缀让导航 badge 与页面里其他 morph 目标不会撞名。
const BADGE_TARGET_PREFIX: &str = "nav-badge-";
/// 名称说明的 morph target 前缀，与徽章前缀不同，`orders-name` 这类 key 不会与别的条目撞名。
const NAME_TARGET_PREFIX: &str = "nav-name-";

#[derive(Clone)]
pub struct NavigationBadge {
    value: Option<Closure<String>>,
    pub(super) color: Closure<Color>,
    tooltip: Option<Closure<String>>,
    dot: bool,
}

impl NavigationBadge {
    /// 同步 badge：值在 render 时求出，适合已经在组件状态里的计数。
    pub fn make(value: impl IntoClosure<String>) -> Self {
        Self {
            value: Some(value.into_closure()),
            color: Closure::value(Color::Primary),
            tooltip: None,
            dot: false,
        }
    }

    /// 延迟 badge：首屏渲染空壳，数值由推送端补。
    /// 每次导航都同步算全部计数会把首屏拖成最慢的那条查询，这条路径把它挪出关键路径。
    pub fn deferred() -> Self {
        Self {
            value: None,
            color: Closure::value(Color::Primary),
            tooltip: None,
            dot: false,
        }
    }

    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = color.into_closure();
        self
    }

    /// 只显示状态点：文字仍在节点里供读屏与折叠侧栏的名称说明使用，视觉上收成圆点。
    pub fn dot(mut self) -> Self {
        self.dot = true;
        self
    }

    pub fn tooltip(mut self, tooltip: impl IntoClosure<String>) -> Self {
        self.tooltip = Some(tooltip.into_closure());
        self
    }

    pub fn is_deferred(&self) -> bool {
        self.value.is_none()
    }

    /// 同步徽章此刻的文字，写进折叠侧栏的名称说明；延迟徽章首屏没有数字，推送端经 `navigation_badge_name_html` 补进说明。
    pub(crate) fn text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        let text = self.value.as_ref()?.get(ctx);
        (!text.is_empty()).then_some(text)
    }

    /// 顶栏横排导航里的徽章：只有同步计数，不带 id 与说明，同一条目在抽屉里的那份仍是唯一的 morph 目标。
    pub(crate) fn render_inline(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) -> bool {
        let Some(text) = self.text(ctx) else {
            return false;
        };
        render_badge_element(None, &text, self.color.get(ctx), self.dot, sink);
        true
    }

    /// 渲染成挂在条目上的元素。同步 badge 求值为空串时不产出节点，延迟 badge 无论如何都要留下空壳，否则推送端找不到 morph 目标。
    /// 说明与其他纯图标控件一样走 SDUI Tooltip；morph 只替换带 id 的徽章本身，外层说明保留。
    pub(crate) fn render(
        &self,
        ctx: &ClosureCtx<'_>,
        key: &str,
        sink: &mut RenderSink<'_>,
    ) -> bool {
        let color = self.color.get(ctx);
        let (target_key, text) = match &self.value {
            Some(value) => {
                let text = value.get(ctx);
                if text.is_empty() {
                    return false;
                }
                (None, text)
            }
            None => (Some(key), String::new()),
        };
        match &self.tooltip {
            Some(tooltip) => {
                let dot = self.dot;
                let badge_html =
                    render_to_string(|s| render_badge_element(target_key, &text, color, dot, s));
                Tooltip::raw_html(tooltip.get(ctx), badge_html)
                    .key(format!("{BADGE_TARGET_PREFIX}{}", slug(key)))
                    .render_schema(ctx, sink);
            }
            None => render_badge_element(target_key, &text, color, self.dot, sink),
        }
        true
    }
}

/// 延迟 badge 的 morph target。推送端用它定位首屏渲染出的空壳，例如 `ctx.morph(navigation_badge_target("orders"), navigation_badge_html(...))`。
pub fn navigation_badge_target(key: &str) -> String {
    format!("{BADGE_TARGET_PREFIX}{}", slug(key))
}

/// 推送端用的替换内容：与首屏空壳同 id、同 class，morph 之后只有文字变化。
/// 计数在 event 或 realtime 推送里算好再调用，render 仍然是同步的。
pub fn navigation_badge_html(key: &str, text: &str, color: Color) -> PreEscaped<String> {
    PreEscaped(render_to_string(|sink| {
        render_badge_element(Some(key), text, color, false, sink);
    }))
}

/// 带延迟徽章的条目在折叠侧栏里的名称说明。折叠后徽章只剩圆点，推送计数时对它再 morph 一次，例如 `ctx.morph(navigation_badge_name_target("orders"), navigation_badge_name_html("orders", "Orders", "12", ctx))`。
pub fn navigation_badge_name_target(key: &str) -> String {
    format!("{NAME_TARGET_PREFIX}{}", slug(key))
}

/// 名称说明的替换内容：`label` 是条目名，`count` 为空串时只写名称，否则按 `sdui-navigation-badge` 写成「Orders (12)」。
pub fn navigation_badge_name_html(
    key: &str,
    label: &str,
    count: &str,
    page: &impl PageLanguage,
) -> PreEscaped<String> {
    let target = navigation_badge_name_target(key);
    let id = format!("lc-{target}");
    let text = badge_name(label, count, page);
    PreEscaped(render_to_string(|sink| {
        view! {
            <span id={&id} data-livecell-id={&target}>{&text}</span>
        }
        .render_to(sink);
    }))
}

/// 折叠侧栏的名称说明：有计数时名称后附计数，与首屏渲染和推送端同一份格式。
pub(crate) fn badge_name(label: &str, count: &str, page: &impl PageLanguage) -> String {
    if count.is_empty() {
        return label.to_string();
    }
    crate::sdui::i18n::builtin().text_with(
        page,
        "sdui-navigation-badge",
        &[
            ("label", MessageArg::Text(label.to_string())),
            ("count", count_arg(count)),
        ],
    )
}

/// 徽章文本是数字时按数字传，覆盖文案里的 `NUMBER($count)` 与复数选择才生效；`99+` 这类文本原样传。
fn count_arg(count: &str) -> MessageArg {
    match count.parse::<f64>() {
        Ok(number) if number.to_string() == count => MessageArg::Number(number),
        _ => MessageArg::Text(count.to_string()),
    }
}

/// 几何与配色复用 Badge 的 filled sm 档，`kxed-nav-badge` 只承担侧栏折叠与空壳隐藏。
fn render_badge_element(
    key: Option<&str>,
    text: &str,
    color: Color,
    dot: bool,
    sink: &mut RenderSink<'_>,
) {
    let mut attrs = AttrBag::new()
        .class(ElementKind::NAV_BADGE.default_classes())
        .class("kxed-badge")
        .class(color.class())
        .data("kxed-size", "sm")
        .data("variant", "filled");
    if dot {
        attrs = attrs.class("kxed-nav-badge-dot");
    }
    if let Some(key) = key {
        let target = navigation_badge_target(key);
        attrs = attrs.id(format!("lc-{target}")).data("livecell-id", target);
    }
    if text.is_empty() {
        attrs = attrs.aria("hidden", "true");
    }
    let has_text = !text.is_empty();
    view! {
        <span ..&attrs>
            @if has_text {
                {text}
            }
        </span>
    }
    .render_to(sink);
}

/// morph target 要能进 `getElementById` 与 `querySelector`，因此只留下字母、数字、连字符与下划线，其余字符统一折成连字符。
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
    use super::{
        navigation_badge_html, navigation_badge_name_html, navigation_badge_name_target,
        navigation_badge_target, NavigationBadge,
    };
    use crate::sdui::render_to_string;
    use crate::sdui::schema::{ClosureCtx, Color};

    #[test]
    fn deferred_badges_render_an_empty_shell_that_the_push_side_can_morph() {
        let badge = NavigationBadge::deferred().color(Color::Danger);
        assert!(badge.is_deferred());
        let mut rendered = false;
        let shell = render_to_string(|sink| {
            rendered = badge.render(&ClosureCtx::empty(), "orders", sink);
        });
        assert!(rendered, "deferred badge always renders a shell");
        assert!(shell.contains("id=\"lc-nav-badge-orders\""));
        assert!(shell.contains("data-livecell-id=\"nav-badge-orders\""));
        assert!(shell.contains("kxed-color-danger"));

        let pushed = navigation_badge_html("orders", "12", Color::Danger).0;
        assert!(pushed.contains("id=\"lc-nav-badge-orders\""));
        assert!(pushed.contains(">12<"));
    }

    #[test]
    fn synchronous_badges_carry_no_morph_target_and_vanish_when_empty() {
        let mut rendered_flag = false;
        let rendered = render_to_string(|sink| {
            rendered_flag = NavigationBadge::make("3").render(&ClosureCtx::empty(), "orders", sink);
        });
        assert!(rendered_flag, "non empty value renders");
        assert!(!rendered.contains("data-livecell-id"));
        assert!(rendered.contains(">3<"));
        assert!(rendered.starts_with(
            "<span class=\"kxed-nav-badge kxed-badge kxed-color-primary\" data-kxed-size=\"sm\" data-variant=\"filled\""
        ));
        let mut empty_flag = true;
        let _ = render_to_string(|sink| {
            empty_flag = NavigationBadge::make("").render(&ClosureCtx::empty(), "orders", sink);
        });
        assert!(!empty_flag);
    }

    #[test]
    fn badge_tooltips_use_the_sdui_tooltip_instead_of_a_native_title() {
        let mut rendered_flag = false;
        let rendered = render_to_string(|sink| {
            rendered_flag = NavigationBadge::deferred()
                .tooltip("Orders awaiting review")
                .render(&ClosureCtx::empty(), "orders", sink);
        });
        assert!(rendered_flag, "deferred badge always renders a shell");
        assert!(!rendered.contains(" title="), "{rendered}");
        assert!(
            rendered.contains("data-kxed-tooltip-text=\"Orders awaiting review\""),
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
        assert_eq!(navigation_badge_name_target("a b/c"), "nav-name-a-b-c");
        assert_ne!(
            navigation_badge_name_target("orders"),
            navigation_badge_target("orders-name")
        );
    }

    #[test]
    fn deferred_badges_leave_a_collapsed_name_that_the_push_side_fills_with_the_count() {
        let navigation = crate::sdui::Navigation::new()
            .items([crate::sdui::NavigationItem::make("Orders", "/orders")
                .badge(NavigationBadge::deferred())])
            .resolve_public("/");
        let html = render_to_string(|sink| {
            crate::sdui::panel::navigation::render_navigation(
                &navigation,
                &ClosureCtx::empty(),
                "Main",
                sink,
            );
        });
        let target = navigation_badge_name_target(navigation.groups()[0].items[0].item_key());
        assert!(
            html.split(&format!(
                "<span id=\"lc-{target}\" data-livecell-id=\"{target}\""
            ))
            .skip(1)
            .any(|rest| {
                rest.split_once('>').is_some_and(|(_, after)| {
                    after.starts_with("<!--kx:t-->Orders<!--/kx:t--></span>")
                })
            }),
            "{html}"
        );
        let pushed = navigation_badge_name_html(
            navigation.groups()[0].items[0].item_key(),
            "Orders",
            "12",
            &ClosureCtx::empty(),
        )
        .0;
        assert!(
            pushed.starts_with(&format!(
                "<span id=\"lc-{target}\" data-livecell-id=\"{target}\""
            )),
            "{pushed}"
        );
        assert!(
            pushed.ends_with("><!--kx:t-->Orders (12)<!--/kx:t--></span>"),
            "{pushed}"
        );
        let empty = navigation_badge_name_html("orders", "Orders", "", &ClosureCtx::empty()).0;
        assert!(
            empty.ends_with("<!--kx:t-->Orders<!--/kx:t--></span>"),
            "{empty}"
        );
    }
}
