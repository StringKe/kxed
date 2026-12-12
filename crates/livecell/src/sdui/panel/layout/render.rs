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
    push_assets, render_with_assets, view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr,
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
        let show_header = has_brand || drawer || has_extra;
        let close_label = drawer.then(|| ctx.sdui("sdui-panel-close-navigation"));
        let close_label_ref = close_label.as_deref().unwrap_or_default();

        let launcher = self.app.app_launcher_resolved(ctx);
        let (footer_html, footer_assets) = render_slots_with_assets(&self.sidebar_footer, ctx);
        let hook_footer = shell_hook_string(ctx, ShellHook::SidebarFooter);
        let show_footer = launcher.is_some() || !footer_html.is_empty() || hook_footer.is_some();

        let header_class = ElementKind::PANEL_SIDEBAR_HEADER.default_classes();
        let section_class = ElementKind::PANEL_SIDEBAR_SECTION.default_classes();
        let close_class = ElementKind::PANEL_SIDEBAR_CLOSE.default_classes();
        let body_class = ElementKind::PANEL_SIDEBAR_BODY.default_classes();
        let footer_class = ElementKind::PANEL_SIDEBAR_FOOTER.default_classes();
        let switcher_ref = switcher.as_ref();
        let extra_header_html_ref = extra_header_html.as_str();
        let extra_header_assets_ref = &extra_header_assets;
        let launcher_ref = launcher.as_ref();
        let footer_html_ref = footer_html.as_str();
        let footer_assets_ref = &footer_assets;
        let hook_footer_ref = hook_footer.as_ref();

        view! {
            <aside ..&aside_attrs>
                {Lazy::new(|s| {
                    render_shell_hook(ctx, ShellHook::SidebarStart, s);
                })}
                @if show_header {
                    <div class={header_class}>
                        {Lazy::new(|s| {
                            if has_brand {
                                if let Some(brand) = &self.app.page.brand {
                                    wrap_brand_in_sidebar(ctx, s, |inner| {
                                        brand.render_with_context(ctx, inner)
                                    });
                                }
                            }
                        })}
                        @if has_section {
                            <div class={section_class} aria-hidden="true" data-kxed-section-title="">
                                {label}
                            </div>
                        }
                        {Lazy::new(|s| {
                            if let Some((switcher_html, switcher_assets)) = switcher_ref {
                                s.buf.push_raw(switcher_html);
                                s.assets.extend_assets(switcher_assets);
                            }
                            if !extra_header_html_ref.is_empty() {
                                s.buf.push_raw(extra_header_html_ref);
                            }
                            s.assets.extend_assets(extra_header_assets_ref);
                        })}
                        @if drawer {
                            <button
                                type="button"
                                class={close_class}
                                aria-label={close_label_ref}
                                title={close_label_ref}
                                x-on:click="close()"
                            >
                                {crate::sdui::icons::x()}
                            </button>
                        }
                    </div>
                }
                <div class={body_class}>
                    {Lazy::new(|s| {
                        wrap_shell(
                            ctx,
                            ShellHook::SidebarNavStart,
                            ShellHook::SidebarNavEnd,
                            s,
                            |inner| {
                                for pane in panes {
                                    render_pane(pane, ctx, inner);
                                }
                            },
                        );
                    })}
                </div>
                @if show_footer {
                    <div class={footer_class}>
                        {Lazy::new(|s| {
                            if let Some((url, label)) = launcher_ref {
                                Self::render_sidebar_launcher_link(url, label, s);
                            }
                            if !footer_html_ref.is_empty() {
                                s.buf.push_raw(footer_html_ref);
                            }
                            s.assets.extend_assets(footer_assets_ref);
                            if let Some((hook_html, hook_assets)) = hook_footer_ref {
                                s.buf.push_raw(hook_html);
                                s.assets.extend_assets(hook_assets);
                            }
                        })}
                    </div>
                }
            </aside>
        }
        .render_to(sink);
        if !show_header {
            sink.assets.extend_assets(extra_header_assets_ref);
        }
        if !show_footer {
            sink.assets.extend_assets(footer_assets_ref);
        }
    }

    /// 窄屏抽屉底部的应用启动器入口（桌面展开侧栏由 CSS 隐藏，窄屏抽屉展示）。
    fn render_sidebar_launcher_link(url: &str, label: &str, sink: &mut RenderSink<'_>) {
        view! {
            <a class="kxed-sidebar-launcher-link" href={url} data-livecell-external="true">
                <span class="kxed-sidebar-launcher-icon" aria-hidden="true">
                    {crate::sdui::icons::app_launcher()}
                </span>
                <span class="kxed-sidebar-launcher-label">{label}</span>
                <span class="kxed-sidebar-launcher-arrow" aria-hidden="true">"→"</span>
            </a>
        }
        .render_to(sink);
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

/// Mix 的段落包一层 `data-kxed-section`，非当前的先藏起来；Side 与 Top 的整棵导航不包。
fn render_pane(pane: &Pane<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    if pane.navigation.is_empty() {
        return;
    }
    let Some(index) = pane.index else {
        render_navigation(&pane.navigation, ctx, &pane.label, sink);
        return;
    };
    let index_s = index.to_string();
    let hidden = !pane.active;
    view! {
        <div data-kxed-section={&index_s} hidden={hidden}>
            {Lazy::new(|s| render_navigation(&pane.navigation, ctx, &pane.label, s))}
        </div>
    }
    .render_to(sink);
}
