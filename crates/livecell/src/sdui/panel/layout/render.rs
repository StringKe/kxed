//! 骨架的 DOM 组装：直接复用 `PageLayout::skip_link`、`AppLayout::render_topbar` 与 `AppLayout::render_content`，
//! 在此之上叠加侧栏、折叠态与窄屏抽屉。折叠态是 `data-kxed-sidebar` 上的取值而不是第二套 class，服务端先写默认值，
//! runtime 的 `kxedSidebar` 读本地偏好后再改同一个属性，首帧因此不会闪一下宽侧栏。

use super::PanelLayout;
use crate::hooks::ShellHook;
use crate::sdui::panel::hook_slots::{shell_hook, wrap_brand_in_sidebar, wrap_shell};
use crate::sdui::panel::navigation::{render_navigation, sections, ResolvedNavigation};
use crate::sdui::panel::page_layout::{slots, PageLayout};
use crate::sdui::panel::NavigationMode;
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{Html, HtmlA, HtmlAside, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};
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

impl SchemaComponent for PanelLayout {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}

impl PanelLayout {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let side = self.side_navigation(ctx);
        let drawer = side.is_some() && (self.collapsible || self.mode == NavigationMode::Top);
        let mut root = HtmlDiv::new()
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
            .attr("style", self.app.page.width.style())
            .child(PageLayout::skip_link(ctx));
        if let Some(start) = shell_hook(ctx, ShellHook::LayoutStart) {
            root = root.child(start);
        }
        if let Some(base) = &self.app.page.base_path {
            root = root.data("livecell-base", base);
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
            root = root.data("kxed-title", doc_title);
        }
        if side.is_some() {
            root = root.data("kxed-sidebar", self.default_sidebar_state());
            if drawer {
                root = root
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
                    .attr("x-bind:data-kxed-sidebar-ready", "ready")
                    .child(
                        HtmlDiv::new()
                            .class("kxed-panel-backdrop")
                            .attr("x-cloak", "")
                            .attr("x-show", "narrow && sidebar")
                            .attr("x-transition:enter", "kxed-motion-fade-enter")
                            .attr("x-transition:leave", "kxed-motion-fade-leave")
                            .attr("x-on:click", "close()")
                            .attr("aria-hidden", "true"),
                    );
            }
        }
        if self.mode != NavigationMode::Side {
            root = root.child(self.topbar_html(ctx, drawer));
        }
        if let Some(panes) = &side {
            root = root.child(self.aside(ctx, panes, drawer));
        }
        root = root.child(self.main_column(ctx, drawer));
        if let Some(end) = shell_hook(ctx, ShellHook::LayoutEnd) {
            root = root.child(end);
        }
        root.to_html().with_assets(&self.app.page.assets)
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
    fn aside(&self, ctx: &ClosureCtx<'_>, panes: &[Pane<'_>], drawer: bool) -> Html {
        let label = panes
            .iter()
            .find(|pane| pane.active)
            .map_or("", |pane| pane.label.as_str());
        let mut aside = HtmlAside::new()
            .id(SIDEBAR_ID)
            .class(ElementKind::PANEL_SIDEBAR.default_classes());
        if drawer {
            aside = aside
                .attr("x-ref", "sidebar")
                .attr("x-on:click", "closeOnLink($event)");
        }
        if let Some(start) = shell_hook(ctx, ShellHook::SidebarStart) {
            aside = aside.child(start);
        }
        let brand = self
            .app
            .page
            .brand
            .as_ref()
            .filter(|_| self.mode != NavigationMode::Mix)
            .map(|brand| wrap_brand_in_sidebar(ctx, brand.render_with_context(ctx)));
        // Mix 的侧栏顶上写出当前一级入口的名称，与顶栏高亮的那一项对应。
        let section = (self.mode == NavigationMode::Mix && !label.is_empty()).then(|| {
            HtmlDiv::new()
                .class(ElementKind::PANEL_SIDEBAR_SECTION.default_classes())
                .aria("hidden", "true")
                .data("kxed-section-title", "")
                .child(Html::text(label))
                .to_html()
        });
        // Side 模式下将 app_switcher 渲染在侧栏头部；Mix 左侧栏绝不渲染 Brand 或 AppSwitcher。
        let switcher = (self.mode == NavigationMode::Side)
            .then(|| self.app_switcher.as_ref().map(|slot| slot.get(ctx)))
            .flatten()
            .filter(|html| !html.__rendered().is_empty());
        let extra = Html::fragment(
            section
                .into_iter()
                .chain(switcher)
                .chain(std::iter::once(slots(&self.sidebar_header, ctx))),
        );
        let close = drawer.then(|| {
            let label = ctx.sdui("sdui-panel-close-navigation");
            HtmlButton::new()
                .r#type("button")
                .class(ElementKind::PANEL_SIDEBAR_CLOSE.default_classes())
                .aria("label", &label)
                .attr("title", &label)
                .attr("x-on:click", "close()")
                .child(crate::sdui::icons::x())
                .to_html()
        });
        if brand.is_some() || close.is_some() || !extra.__rendered().is_empty() {
            aside = aside.child(
                HtmlDiv::new()
                    .class(ElementKind::PANEL_SIDEBAR_HEADER.default_classes())
                    .children(brand.into_iter().chain(std::iter::once(extra)).chain(close))
                    .to_html(),
            );
        }
        let navigation = wrap_shell(
            ctx,
            ShellHook::SidebarNavStart,
            Html::fragment(panes.iter().map(|pane| pane_html(pane, ctx))),
            ShellHook::SidebarNavEnd,
        );
        aside = aside.child(
            HtmlDiv::new()
                .class(ElementKind::PANEL_SIDEBAR_BODY.default_classes())
                .child(navigation)
                .to_html(),
        );
        let launcher_link = self.sidebar_launcher_link(ctx);
        let footer = slots(&self.sidebar_footer, ctx);
        let hook_footer = shell_hook(ctx, ShellHook::SidebarFooter);
        if launcher_link.is_some() || !footer.__rendered().is_empty() || hook_footer.is_some() {
            aside = aside.child(
                HtmlDiv::new()
                    .class(ElementKind::PANEL_SIDEBAR_FOOTER.default_classes())
                    .children(
                        launcher_link
                            .into_iter()
                            .chain(std::iter::once(footer))
                            .chain(hook_footer),
                    )
                    .to_html(),
            );
        }
        aside.to_html()
    }

    /// 窄屏抽屉底部的应用启动器入口（桌面展开侧栏由 CSS 隐藏，窄屏抽屉展示）。
    fn sidebar_launcher_link(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let (url, label) = self.app.app_launcher_resolved(ctx)?;
        Some(
            HtmlA::new()
                .class("kxed-sidebar-launcher-link")
                .href(url)
                .data("livecell-external", "true")
                .child(
                    HtmlSpan::new()
                        .class("kxed-sidebar-launcher-icon")
                        .aria("hidden", "true")
                        .child(crate::sdui::icons::app_launcher())
                        .to_html(),
                )
                .child(
                    HtmlSpan::new()
                        .class("kxed-sidebar-launcher-label")
                        .child(Html::text(&label))
                        .to_html(),
                )
                .child(
                    HtmlSpan::new()
                        .class("kxed-sidebar-launcher-arrow")
                        .aria("hidden", "true")
                        .child(Html::text("→"))
                        .to_html(),
                )
                .to_html(),
        )
    }

    fn main_column(&self, ctx: &ClosureCtx<'_>, drawer: bool) -> Html {
        let mut column = HtmlDiv::new().class(ElementKind::PANEL_MAIN.default_classes());
        if drawer {
            column = column.attr("x-bind:inert", "narrow && sidebar");
        }
        if self.mode == NavigationMode::Side && self.topbar {
            column = column.child(self.topbar_html(ctx, drawer));
        }
        if let Some(tabs) = self.tabs_html(ctx) {
            column = column.child(tabs);
        }
        let before_subnav = if !self.topbar || self.mode != NavigationMode::Side {
            self.breadcrumb.render_with_context(ctx)
        } else {
            Html::default()
        };
        column = column.child(self.app.render_content(ctx, before_subnav));
        if let Some(footer) = self.app.page.footer_html(ctx) {
            column = column.child(footer);
        }
        column.to_html()
    }
}

/// Mix 的段落包一层 `data-kxed-section`，非当前的先藏起来；Side 与 Top 的整棵导航不包。
fn pane_html(pane: &Pane<'_>, ctx: &ClosureCtx<'_>) -> Html {
    if pane.navigation.is_empty() {
        return Html::default();
    }
    let navigation = render_navigation(&pane.navigation, ctx, &pane.label);
    let Some(index) = pane.index else {
        return navigation;
    };
    let mut wrapper = HtmlDiv::new()
        .data("kxed-section", index.to_string())
        .child(navigation);
    if !pane.active {
        wrapper = wrapper.attr("hidden", "");
    }
    wrapper.to_html()
}
