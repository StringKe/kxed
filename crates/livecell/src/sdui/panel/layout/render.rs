//! 骨架的 DOM 组装：直接复用 `PageLayout::render_skip_link`、`AppLayout::render_topbar` 与 `AppLayout::render_content`，
//! 在此之上叠加侧栏、折叠态与窄屏抽屉。折叠态是 `data-kxed-sidebar` 上的取值而不是第二套 class，服务端先写默认值，
//! runtime 的 `kxedSidebar` 读本地偏好后再改同一个属性，首帧因此不会闪一下宽侧栏。

use super::PanelLayout;
use crate::hooks::ShellHook;
use crate::sdui::panel::hook_slots::{
    render_shell_hook, shell_hook_string, wrap_brand_in_sidebar, wrap_shell,
};
use crate::sdui::panel::navigation::{render_navigation, sections, ResolvedNavigation};
use crate::sdui::panel::page_layout::{render_slots_with_assets, PageLayout};
use crate::sdui::panel::NavigationMode;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{
    push_assets, render_with_assets, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr,
};
use std::borrow::Cow;

/// 侧栏的 DOM id。折叠按钮用 `aria-controls` 指向它，读屏因此知道按钮控制的是哪块区域。
pub(super) const SIDEBAR_ID: &str = "kxed-panel-sidebar";

/// 侧栏里的一棵导航树。Mix 的每个一级入口一段，`index` 是它在顶栏里的序号；非当前的段落带 `hidden`。
struct Pane<'a> {
    index: Option<usize>,
    label: String,
    active: bool,
    navigation: Cow<'a, ResolvedNavigation>,
}

impl PanelLayout {
    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let side = self.side_navigation(ctx);
        let drawer = side.is_some() && (self.collapsible || self.mode == NavigationMode::Top);
        let mut root_attrs = AttrBag::new()
            .class(ElementKind::PANEL.default_classes())
            .data("kxed-layout", self.mode.token())
            .data(
                "kxed-header",
                if self.app.page.fixed_header {
                    "fixed"
                } else {
                    "static"
                },
            )
            .data("kxed-content", self.app.page.width.name())
            .attr("style", self.app.page.width.style());
        if let Some(base) = &self.app.page.base_path {
            root_attrs = root_attrs.data("livecell-base", base);
        }
        let page_title = self
            .tab_title
            .as_ref()
            .or(self.app.page.heading.as_ref())
            .map(|t| t.get(ctx))
            .or_else(|| self.breadcrumb.items().last().map(|i| i.label_text(ctx)))
            .or_else(|| {
                self.navigation
                    .active_trail()
                    .last()
                    .map(|i| i.label_text(ctx))
            });
        if let Some(doc_title) = self.app.page.document_title(ctx, page_title.as_deref()) {
            root_attrs = root_attrs.data("kxed-title", doc_title);
        }
        if side.is_some() {
            root_attrs = root_attrs.data("kxed-sidebar", self.default_sidebar_state());
            if drawer {
                root_attrs = root_attrs
                    .attr("x-data", "kxedSidebar()")
                    .data("kxed-sidebar-collapsible", "true")
                    .data("kxed-sidebar-key", self.sidebar_storage_key())
                    .attr("x-on:keydown.escape", "close()")
                    .attr("x-on:keydown.tab", "trap($event)")
                    .attr("x-bind:data-kxed-sidebar", "desktop ? 'open' : 'collapsed'")
                    .attr(
                        "x-bind:data-kxed-drawer",
                        "narrow && sidebar ? 'open' : 'closed'",
                    )
                    .attr("x-bind:data-kxed-sidebar-ready", "ready");
            }
        }

        sink.buf.push_static("<div");
        root_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        PageLayout::render_skip_link(ctx, sink);
        render_shell_hook(ctx, ShellHook::LayoutStart, sink);
        if side.is_some() && drawer {
            sink.buf.push_static(
                "<div class=\"kxed-panel-backdrop\" x-cloak=\"\" x-show=\"narrow &amp;&amp; sidebar\" x-transition:enter=\"kxed-motion-fade-enter\" x-transition:leave=\"kxed-motion-fade-leave\" x-on:click=\"close()\" aria-hidden=\"true\"></div>",
            );
        }
        if self.mode != NavigationMode::Side {
            self.render_topbar(ctx, drawer, sink);
        }
        if let Some(panes) = &side {
            self.render_aside(ctx, panes, drawer, sink);
        }
        self.render_main_column(ctx, drawer, sink);
        render_shell_hook(ctx, ShellHook::LayoutEnd, sink);
        sink.buf.push_static("</div>");
        push_assets(sink, &self.app.page.assets);
    }

    /// 侧栏里放哪些树：Side 是整棵导航；Top 只有窄屏抽屉，放整棵导航；Mix 每个有条目的一级入口各放一段，当前入口没有条目就不出侧栏。
    fn side_navigation(&self, ctx: &ClosureCtx<'_>) -> Option<Vec<Pane<'_>>> {
        let whole = || {
            vec![Pane {
                index: None,
                label: self.navigation_name(ctx),
                active: true,
                navigation: Cow::Borrowed(&self.navigation),
            }]
        };
        match self.mode {
            NavigationMode::Side => self.sidebar.then(whole),
            NavigationMode::Top => (!self.navigation.is_empty()).then(whole),
            NavigationMode::Mix => {
                let panes: Vec<Pane<'_>> = if self.sidebar {
                    sections(&self.navigation, ctx)
                        .into_iter()
                        .map(|section| Pane {
                            index: Some(section.index),
                            label: section.label,
                            active: section.active,
                            navigation: Cow::Owned(section.navigation),
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                (!panes.is_empty()).then_some(panes)
            }
        }
    }

    /// Top 的抽屉在窄屏默认关着，桌面上不出现。
    pub(super) const fn default_sidebar_state(&self) -> &'static str {
        if self.collapsed || matches!(self.mode, NavigationMode::Top) {
            "collapsed"
        } else {
            "open"
        }
    }

    fn sidebar_storage_key(&self) -> String {
        match self.sidebar_scope.as_deref() {
            Some(scope) if !scope.is_empty() => format!("{}:{scope}", Self::SIDEBAR_STORAGE_KEY),
            _ => Self::SIDEBAR_STORAGE_KEY.to_owned(),
        }
    }

    pub(super) fn navigation_name(&self, ctx: &ClosureCtx<'_>) -> String {
        self.navigation_label.as_ref().map_or_else(
            || ctx.sdui(crate::sdui::panel::navigation::DEFAULT_NAVIGATION_LABEL),
            |label| label.get(ctx),
        )
    }

    /// Mix 的品牌位在顶栏上，侧栏不重复；Top 的抽屉顶上仍放品牌位，窄屏打开抽屉时知道在哪个产品里。
    fn render_aside(
        &self,
        ctx: &ClosureCtx<'_>,
        panes: &[Pane<'_>],
        drawer: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let label = panes
            .iter()
            .find(|pane| pane.active)
            .map_or("", |pane| pane.label.as_str());
        let mut aside_attrs = AttrBag::new()
            .id(SIDEBAR_ID)
            .class(ElementKind::PANEL_SIDEBAR.default_classes());
        if drawer {
            aside_attrs = aside_attrs
                .attr("x-ref", "sidebar")
                .attr("x-on:click", "closeOnLink($event)");
        }
        sink.buf.push_static("<aside");
        aside_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        render_shell_hook(ctx, ShellHook::SidebarStart, sink);

        let has_brand = self.app.page.brand.is_some() && self.mode != NavigationMode::Mix;
        let has_section = self.mode == NavigationMode::Mix && !label.is_empty();
        let switcher = (self.mode == NavigationMode::Side)
            .then(|| {
                self.app_switcher.as_ref().and_then(|node| {
                    let (html, assets) = render_with_assets(|s| node.render(ctx, s));
                    if html.is_empty() {
                        sink.assets.extend_assets(&assets);
                        None
                    } else {
                        Some((html, assets))
                    }
                })
            })
            .flatten();
        let (extra_header_html, extra_header_assets) =
            render_slots_with_assets(&self.sidebar_header, ctx);
        let has_extra = has_section || switcher.is_some() || !extra_header_html.is_empty();
        if has_brand || drawer || has_extra {
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::PANEL_SIDEBAR_HEADER.default_classes());
            sink.buf.push_static("\">");
            if has_brand {
                if let Some(brand) = &self.app.page.brand {
                    wrap_brand_in_sidebar(ctx, sink, |s| brand.render_with_context(ctx, s));
                }
            }
            if has_section {
                sink.buf.push_static("<div class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_SIDEBAR_SECTION.default_classes());
                sink.buf
                    .push_static("\" aria-hidden=\"true\" data-kxed-section-title=\"\">");
                sink.buf.push_escaped(label);
                sink.buf.push_static("</div>");
            }
            if let Some((switcher_html, switcher_assets)) = &switcher {
                sink.buf.push_raw(switcher_html);
                sink.assets.extend_assets(switcher_assets);
            }
            if !extra_header_html.is_empty() {
                sink.buf.push_raw(&extra_header_html);
            }
            sink.assets.extend_assets(&extra_header_assets);
            if drawer {
                let close_label = ctx.sdui("sdui-panel-close-navigation");
                sink.buf.push_static("<button type=\"button\" class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_SIDEBAR_CLOSE.default_classes());
                sink.buf.push_static("\" aria-label=\"");
                sink.buf.push_attr_escaped(&close_label);
                sink.buf.push_static("\" title=\"");
                sink.buf.push_attr_escaped(&close_label);
                sink.buf.push_static("\" x-on:click=\"close()\">");
                crate::sdui::icons::x().render_to(sink);
                sink.buf.push_static("</button>");
            }
            sink.buf.push_static("</div>");
        } else {
            sink.assets.extend_assets(&extra_header_assets);
        }

        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::PANEL_SIDEBAR_BODY.default_classes());
        sink.buf.push_static("\">");
        wrap_shell(
            ctx,
            ShellHook::SidebarNavStart,
            ShellHook::SidebarNavEnd,
            sink,
            |sink| {
                for pane in panes {
                    render_pane(pane, ctx, sink);
                }
            },
        );
        sink.buf.push_static("</div>");

        let launcher = self.app.app_launcher_resolved(ctx);
        let (footer_html, footer_assets) = render_slots_with_assets(&self.sidebar_footer, ctx);
        let hook_footer = shell_hook_string(ctx, ShellHook::SidebarFooter);
        if launcher.is_some() || !footer_html.is_empty() || hook_footer.is_some() {
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::PANEL_SIDEBAR_FOOTER.default_classes());
            sink.buf.push_static("\">");
            if let Some((url, label)) = &launcher {
                Self::render_sidebar_launcher_link(url, label, sink);
            }
            if !footer_html.is_empty() {
                sink.buf.push_raw(&footer_html);
            }
            sink.assets.extend_assets(&footer_assets);
            if let Some((hook_html, hook_assets)) = &hook_footer {
                sink.buf.push_raw(hook_html);
                sink.assets.extend_assets(hook_assets);
            }
            sink.buf.push_static("</div>");
        } else {
            sink.assets.extend_assets(&footer_assets);
        }
        sink.buf.push_static("</aside>");
    }

    /// 窄屏抽屉底部的应用启动器入口（桌面展开侧栏由 CSS 隐藏，窄屏抽屉展示）。
    fn render_sidebar_launcher_link(url: &str, label: &str, sink: &mut RenderSink<'_>) {
        sink.buf
            .push_static("<a class=\"kxed-sidebar-launcher-link\" href=\"");
        sink.buf.push_attr_escaped(url);
        sink.buf.push_static(
            "\" data-livecell-external=\"true\"><span class=\"kxed-sidebar-launcher-icon\" aria-hidden=\"true\">",
        );
        crate::sdui::icons::app_launcher().render_to(sink);
        sink.buf
            .push_static("</span><span class=\"kxed-sidebar-launcher-label\">");
        sink.buf.push_escaped(label);
        sink.buf.push_static(
            "</span><span class=\"kxed-sidebar-launcher-arrow\" aria-hidden=\"true\">→</span></a>",
        );
    }

    fn render_main_column(&self, ctx: &ClosureCtx<'_>, drawer: bool, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new().class(ElementKind::PANEL_MAIN.default_classes());
        if drawer {
            attrs = attrs.attr("x-bind:inert", "narrow && sidebar");
        }
        sink.buf.push_static("<div");
        attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        if self.mode == NavigationMode::Side && self.topbar {
            self.render_topbar(ctx, drawer, sink);
        }
        self.render_tabs(ctx, sink);
        let before_subnav = Lazy(|s: &mut RenderSink<'_>| {
            if !self.topbar || self.mode != NavigationMode::Side {
                self.breadcrumb.render_with_context(ctx, s);
            }
        });
        self.app.render_content(ctx, before_subnav, sink);
        self.app.page.render_footer(ctx, sink);
        sink.buf.push_static("</div>");
    }
}

/// Mix 的段落包一层 `data-kxed-section`，非当前的先藏起来；Side 与 Top 的整棵导航不包。
fn render_pane(pane: &Pane<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    if pane.navigation.is_empty() {
        return;
    }
    let Some(index) = pane.index else {
        render_navigation(&pane.navigation, ctx, &pane.label, sink);
        return;
    };
    sink.buf.push_static("<div data-kxed-section=\"");
    sink.buf.push_usize(index);
    sink.buf.push_static("\"");
    if !pane.active {
        sink.buf.push_static(" hidden=\"\"");
    }
    sink.buf.push_static(">");
    render_navigation(&pane.navigation, ctx, &pane.label, sink);
    sink.buf.push_static("</div>");
}
