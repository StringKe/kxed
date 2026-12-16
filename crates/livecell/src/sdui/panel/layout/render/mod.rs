//! 骨架的 DOM 组装：直接复用 `PageLayout::render_skip_link`、`AppLayout::render_topbar` 与 `AppLayout::render_content`，
//! 在此之上叠加侧栏、折叠态与窄屏抽屉。折叠态是 `data-kxed-sidebar` 上的取值而不是第二套 class，服务端先写默认值，
//! runtime 的 `kxedSidebar` 读本地偏好后再改同一个属性，首帧因此不会闪一下宽侧栏。

mod aside;

use super::PanelLayout;
use crate::hooks::ShellHook;
use crate::sdui::panel::hook_slots::render_shell_hook;
use crate::sdui::panel::navigation::{sections, ResolvedNavigation};
use crate::sdui::panel::page_layout::PageLayout;
use crate::sdui::panel::NavigationMode;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{push_assets, view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};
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
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_ui_extras(sink);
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
                    .attr("x-on:keydown.escape.window", "close()")
                    .attr("x-on:keydown.tab.window", "trap($event)")
                    .attr("x-bind:data-kxed-sidebar", "desktop ? 'open' : 'collapsed'")
                    .attr(
                        "x-bind:data-kxed-drawer",
                        "narrow && sidebar ? 'open' : 'closed'",
                    )
                    .attr("x-bind:data-kxed-sidebar-ready", "ready");
            }
        }

        let show_backdrop = side.is_some() && drawer;
        let side_ref = side.as_deref();
        view! {
            <div ..&root_attrs>
                {Lazy::new(|s| {
                    PageLayout::render_skip_link(ctx, s);
                    render_shell_hook(ctx, ShellHook::LayoutStart, s);
                })}
                @if show_backdrop {
                    <div
                        class="kxed-panel-backdrop"
                        x-cloak=""
                        x-show="narrow && sidebar"
                        x-transition:enter="kxed-motion-fade-enter"
                        x-transition:leave="kxed-motion-fade-leave"
                        x-on:click="close()"
                        aria-hidden="true"
                    ></div>
                }
                {Lazy::new(|s| {
                    if self.mode != NavigationMode::Side {
                        self.render_topbar(ctx, drawer, s);
                    }
                    if let Some(panes) = side_ref {
                        self.render_aside(ctx, panes, drawer, s);
                    }
                    self.render_main_column(ctx, drawer, s);
                    render_shell_hook(ctx, ShellHook::LayoutEnd, s);
                })}
            </div>
        }
        .render_to(sink);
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

    fn render_main_column(&self, ctx: &ClosureCtx<'_>, drawer: bool, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new().class(ElementKind::PANEL_MAIN.default_classes());
        if drawer {
            attrs = attrs.attr("x-bind:inert", "narrow && sidebar");
        }
        view! {
            <div ..&attrs>
                {Lazy::new(|s| {
                    if self.mode == NavigationMode::Side && self.topbar {
                        self.render_topbar(ctx, drawer, s);
                    }
                    self.render_tabs(ctx, s);
                    let before_subnav = Lazy(|inner: &mut RenderSink<'_>| {
                        if !self.topbar || self.mode != NavigationMode::Side {
                            self.breadcrumb.render_with_context(ctx, inner);
                        }
                    });
                    self.app.render_content(ctx, before_subnav, s);
                    self.app.page.render_footer(ctx, s);
                })}
            </div>
        }
        .render_to(sink);
    }
}
