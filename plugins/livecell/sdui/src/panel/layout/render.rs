//! 骨架的 DOM 组装。折叠态是 `data-kxed-sidebar` 上的取值而不是第二套 class，
//! 服务端先写默认值，Alpine 接管后再改同一个属性，首帧因此不会闪一下宽侧栏。

use super::PanelLayout;
use crate::panel::navigation::render_navigation;
use crate::schema::{Closure, ClosureCtx, ElementKind, SchemaComponent};
use crate::{
    Html, HtmlAside, HtmlButton, HtmlDiv, HtmlH1, HtmlHeader, HtmlMain, HtmlP, HtmlSpan, ToHtml,
};

/// 侧栏的 DOM id。折叠按钮用 `aria-controls` 指向它，读屏因此知道按钮控制的是哪块区域。
const SIDEBAR_ID: &str = "kxed-panel-sidebar";

impl SchemaComponent for PanelLayout {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}

impl PanelLayout {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut root = HtmlDiv::new()
            .class(ElementKind::PANEL.default_classes())
            .data("kxed-content", self.width.name())
            .attr("style", self.width.style());
        if self.sidebar {
            root = root.data("kxed-sidebar", self.default_sidebar_state());
            if self.collapsible {
                root = root
                    .attr("x-data", self.sidebar_state())
                    .data("kxed-sidebar-collapsible", "true")
                    .attr("x-on:keydown.escape", "close()")
                    .attr("x-on:keydown.tab", "trap($event)")
                    .attr("x-bind:data-kxed-sidebar", "sidebar ? 'open' : 'collapsed'")
                    .child(
                        HtmlDiv::new()
                            .class("kxed-panel-backdrop")
                            .attr("x-cloak", "")
                            .attr("x-show", "narrow && sidebar")
                            .attr("x-on:click", "close()")
                            .attr("aria-hidden", "true"),
                    );
            }
            root = root.child(self.aside(ctx));
        }
        root.child(self.main_column(ctx))
            .to_html()
            .with_assets(&self.assets)
    }

    const fn default_sidebar_state(&self) -> &'static str {
        if self.collapsed {
            "collapsed"
        } else {
            "open"
        }
    }

    /// 折叠态先读本地偏好，读不到才用页面声明的默认值。
    fn sidebar_state(&self) -> &'static str {
        include_str!("../../../assets/panel-state.js")
    }

    fn aside(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut aside = HtmlAside::new()
            .id(SIDEBAR_ID)
            .class(ElementKind::PANEL_SIDEBAR.default_classes());
        if self.collapsible {
            aside = aside
                .attr("x-ref", "sidebar")
                .attr(
                    "x-on:click",
                    "if ($event.target.closest('a[href]')) close()",
                )
                .child(
                    HtmlButton::new()
                        .r#type("button")
                        .class("kxed-panel-sidebar-close")
                        .attr("x-on:click", "close()")
                        .child(Html::text("Close navigation")),
                );
        }
        let brand = self
            .brand
            .as_ref()
            .map(|brand| brand.render_with_context(ctx));
        let extra = slots(&self.sidebar_header, ctx);
        if brand.is_some() || !extra.as_str().is_empty() {
            aside = aside.child(
                HtmlDiv::new()
                    .class(ElementKind::PANEL_SIDEBAR_HEADER.default_classes())
                    .children(brand.into_iter().chain(std::iter::once(extra)))
                    .to_html(),
            );
        }
        aside = aside.child(
            HtmlDiv::new()
                .class(ElementKind::PANEL_SIDEBAR_BODY.default_classes())
                .child(self.navigation_html(ctx))
                .to_html(),
        );
        let footer = slots(&self.sidebar_footer, ctx);
        if !footer.as_str().is_empty() {
            aside = aside.child(
                HtmlDiv::new()
                    .class(ElementKind::PANEL_SIDEBAR_FOOTER.default_classes())
                    .child(footer)
                    .to_html(),
            );
        }
        aside.to_html()
    }

    fn navigation_html(&self, ctx: &ClosureCtx<'_>) -> Html {
        if self.navigation.is_empty() {
            return Html::default();
        }
        let label = self.navigation_label.as_ref().map_or_else(
            || crate::panel::navigation::DEFAULT_NAVIGATION_LABEL.to_string(),
            |label| label.get(ctx),
        );
        render_navigation(&self.navigation, ctx, &label)
    }

    fn main_column(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut column = HtmlDiv::new().class(ElementKind::PANEL_MAIN.default_classes());
        if self.sidebar && self.collapsible {
            column = column.attr("x-bind:inert", "narrow && sidebar");
        }
        if self.topbar {
            column = column.child(self.topbar_html(ctx));
        }
        column.child(self.content(ctx)).to_html()
    }

    fn topbar_html(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut start = HtmlDiv::new().class(ElementKind::PANEL_TOPBAR_START.default_classes());
        if self.sidebar && self.collapsible {
            start = start.child(self.toggle(ctx));
        }
        start = start
            .child(self.breadcrumb.render_with_context(ctx))
            .child(slots(&self.topbar_start, ctx));
        let mut end = HtmlDiv::new()
            .class(ElementKind::PANEL_TOPBAR_END.default_classes())
            .child(slots(&self.topbar_end, ctx));
        if let Some(switch) = &self.theme_switch {
            end = end.child(switch.render_with_context(ctx));
        }
        HtmlHeader::new()
            .class(ElementKind::PANEL_TOPBAR.default_classes())
            .child(start.to_html())
            .child(end.to_html())
            .to_html()
    }

    fn toggle(&self, ctx: &ClosureCtx<'_>) -> Html {
        let expanded = (!self.collapsed).to_string();
        HtmlButton::new()
            .class(ElementKind::PANEL_TOGGLE.default_classes())
            .r#type("button")
            .aria("label", self.toggle_label.get(ctx))
            .aria("controls", SIDEBAR_ID)
            .aria("expanded", expanded)
            .attr("x-ref", "toggle")
            .attr("x-bind:aria-expanded", "sidebar")
            .attr("x-on:click", "toggle()")
            .child(
                HtmlSpan::new()
                    .class(ElementKind::PANEL_TOGGLE_ICON.default_classes())
                    .aria("hidden", "true")
                    .to_html(),
            )
            .to_html()
    }

    /// topbar 关掉时面包屑改挂在内容区顶部，否则它会连同整条 topbar 一起消失。
    fn content(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut inner = HtmlDiv::new().class(ElementKind::PANEL_CONTENT_INNER.default_classes());
        if !self.topbar {
            inner = inner.child(self.breadcrumb.render_with_context(ctx));
        }
        if let Some(sub_navigation) = &self.sub_navigation {
            inner = inner.child(sub_navigation.render_with_context(ctx));
        }
        if let Some(header) = self.header(ctx) {
            inner = inner.child(header);
        }
        inner = inner
            .child(self.schema.get(ctx).render(ctx))
            .children(self.children.clone());
        HtmlMain::new()
            .class(ElementKind::PANEL_CONTENT.default_classes())
            .child(inner.to_html())
            .to_html()
    }

    fn header(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let heading = self.heading.as_ref().map(|heading| {
            HtmlH1::new()
                .class(ElementKind::PANEL_HEADING.default_classes())
                .child(Html::text(&heading.get(ctx)))
                .to_html()
        });
        let subheading = self.subheading.as_ref().map(|subheading| {
            HtmlP::new()
                .class(ElementKind::PANEL_SUBHEADING.default_classes())
                .child(Html::text(&subheading.get(ctx)))
                .to_html()
        });
        let actions = slots(&self.header_actions, ctx);
        if heading.is_none() && subheading.is_none() && actions.as_str().is_empty() {
            return None;
        }
        let titles = HtmlDiv::new()
            .children(heading.into_iter().chain(subheading))
            .to_html();
        let mut header = HtmlHeader::new()
            .class(ElementKind::PANEL_HEADER.default_classes())
            .child(titles);
        if !actions.as_str().is_empty() {
            header = header.child(
                HtmlDiv::new()
                    .class(ElementKind::PANEL_HEADER_ACTIONS.default_classes())
                    .child(actions)
                    .to_html(),
            );
        }
        Some(header.to_html())
    }
}

fn slots(slots: &[Closure<Html>], ctx: &ClosureCtx<'_>) -> Html {
    Html::fragment(slots.iter().map(|slot| slot.get(ctx)))
}
