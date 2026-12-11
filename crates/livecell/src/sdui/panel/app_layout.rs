//! 登录后无侧栏应用页壳（位于 `PageLayout` 与 `PanelLayout` 之间），供 `/account/*` 等无侧栏单页使用。
//! 顶栏承载品牌、返回入口与右侧工具条，正文居中并支持 `SubNavigation`；`PanelLayout` 直接组合本结构复用顶栏与主内容区。

use super::brand::Brand;
use super::hook_slots::{shell_hook, wrap_brand_in_topbar, wrap_shell};
use super::page_layout::{slots, PageLayout};
use super::subnav::SubNavigation;
use super::theme_switch::ThemeSwitch;
use super::width::ContentWidth;
use crate::hooks::ShellHook;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema};
use crate::sdui::{Html, HtmlA, HtmlDiv, HtmlHeader, HtmlSpan, Script, Style, ToHtml};

pub struct AppLayout {
    pub(super) page: PageLayout,
    pub(super) app_launcher: Option<(Closure<String>, Closure<String>)>,
    pub(super) back_link: Option<(Closure<String>, Closure<String>)>,
    pub(super) sub_navigation: Option<SubNavigation>,
}

impl AppLayout {
    pub fn make() -> Self {
        Self {
            page: PageLayout::make().theme_switch(ThemeSwitch::make()),
            app_launcher: None,
            back_link: None,
            sub_navigation: None,
        }
    }

    pub fn style(mut self, style: Style) -> Self {
        self.page = self.page.style(style);
        self
    }

    pub fn script(mut self, script: Script) -> Self {
        self.page = self.page.script(script);
        self
    }

    pub fn brand(mut self, brand: Brand) -> Self {
        self.page = self.page.brand(brand);
        self
    }

    /// 顶栏最左端的应用启动器 9-dot 入口。
    pub fn app_launcher(
        mut self,
        url: impl IntoClosure<String>,
        label: impl IntoClosure<String>,
    ) -> Self {
        self.app_launcher = Some((url.into_closure(), label.into_closure()));
        self
    }

    /// 顶栏左侧 Brand 旁的轻量返回入口（例如「返回后台」）。
    pub fn back_link(
        mut self,
        label: impl IntoClosure<String>,
        href: impl IntoClosure<String>,
    ) -> Self {
        self.back_link = Some((label.into_closure(), href.into_closure()));
        self
    }

    pub fn sub_navigation(mut self, sub_navigation: SubNavigation) -> Self {
        self.sub_navigation = Some(sub_navigation);
        self
    }

    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.page = self.page.heading(heading);
        self
    }

    pub fn subheading(mut self, subheading: impl IntoClosure<String>) -> Self {
        self.page = self.page.subheading(subheading);
        self
    }

    pub fn width(mut self, width: ContentWidth) -> Self {
        self.page = self.page.width(width);
        self
    }

    pub fn narrow(self) -> Self {
        self.width(ContentWidth::Narrow)
    }

    pub fn wide(self) -> Self {
        self.width(ContentWidth::Wide)
    }

    pub fn full_width(self) -> Self {
        self.width(ContentWidth::Full)
    }

    pub fn base_path(mut self, base: impl Into<String>) -> Self {
        self.page = self.page.base_path(base);
        self
    }

    pub fn without_fixed_header(mut self) -> Self {
        self.page = self.page.without_fixed_header();
        self
    }

    pub fn theme_switch(mut self, switch: ThemeSwitch) -> Self {
        self.page = self.page.theme_switch(switch);
        self
    }

    pub fn without_theme_switch(mut self) -> Self {
        self.page = self.page.without_theme_switch();
        self
    }

    pub fn topbar_start(mut self, content: impl IntoClosure<Html>) -> Self {
        self.page = self.page.header_start(content);
        self
    }

    pub fn topbar_end(mut self, content: impl IntoClosure<Html>) -> Self {
        self.page = self.page.header_end(content);
        self
    }

    pub fn header_action(mut self, content: impl IntoClosure<Html>) -> Self {
        self.page = self.page.header_action(content);
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.page = self.page.schema(schema);
        self
    }

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.page = self.page.child(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.page = self.page.children(children);
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut root = HtmlDiv::new()
            .class(ElementKind::PANEL.default_classes())
            .class("kxed-app-layout")
            .data("kxed-layout", "app")
            .data(
                "kxed-header",
                if self.page.fixed_header {
                    "fixed"
                } else {
                    "static"
                },
            )
            .data("kxed-content", self.page.width.name())
            .attr("style", self.page.width.style())
            .child(PageLayout::skip_link(ctx));
        if let Some(start) = shell_hook(ctx, ShellHook::LayoutStart) {
            root = root.child(start);
        }
        if let Some(base) = &self.page.base_path {
            root = root.data("livecell-base", base);
        }
        if let Some(doc_title) = self.page.document_title(ctx, None) {
            root = root.data("kxed-title", doc_title);
        }
        let mut main_col = HtmlDiv::new()
            .class(ElementKind::PANEL_MAIN.default_classes())
            .child(self.render_content(ctx, Html::default()));
        if let Some(footer) = self.page.footer_html(ctx) {
            main_col = main_col.child(footer);
        }
        root = root
            .child(self.render_topbar(ctx, Html::default(), None, Html::default(), None, true))
            .child(main_col.to_html());
        if let Some(end) = shell_hook(ctx, ShellHook::LayoutEnd) {
            root = root.child(end);
        }
        root.to_html().with_assets(&self.page.assets)
    }

    /// 供 `AppLayout` 与 `PanelLayout` 共用的统一顶栏渲染：左侧排布启动器、返回、应用切换器、品牌与前置槽，中间放主导航，右侧复用 `PageLayout::render_topbar_end`。
    pub(super) fn render_topbar(
        &self,
        ctx: &ClosureCtx<'_>,
        start_leading: Html,
        app_switcher: Option<Html>,
        start_trailing: Html,
        center: Option<Html>,
        include_brand: bool,
    ) -> Html {
        let mut start = HtmlDiv::new().class(ElementKind::PANEL_TOPBAR_START.default_classes());
        if !start_leading.__rendered().is_empty() {
            start = start.child(start_leading);
        }
        if let Some(hook_start) = shell_hook(ctx, ShellHook::TopbarStart) {
            start = start.child(hook_start);
        }
        let launcher = self.app_launcher_html(ctx);
        let back = self.back_link_html(ctx);
        let switcher = app_switcher.filter(|html| !html.__rendered().is_empty());
        let brand = (include_brand && switcher.is_none())
            .then(|| {
                self.page
                    .brand
                    .as_ref()
                    .map(|b| wrap_brand_in_topbar(ctx, b.render_with_context(ctx)))
            })
            .flatten();
        let extra_start = slots(&self.page.header_start, ctx);
        let has_trailing =
            !start_trailing.__rendered().is_empty() || !extra_start.__rendered().is_empty();
        let has_center = center.as_ref().is_some_and(|c| !c.__rendered().is_empty());
        let has_launcher_or_back = launcher.is_some() || back.is_some();
        let divider_after_controls = if switcher.is_some() {
            has_center || has_trailing
        } else {
            has_launcher_or_back && (brand.is_some() || has_center || has_trailing)
        };

        if let Some(launcher) = launcher {
            start = start.child(launcher);
        }
        if let Some(back) = back {
            start = start.child(back);
        }
        if let Some(switcher) = switcher {
            start = start.child(switcher);
        }
        if divider_after_controls {
            start = start.child(Self::topbar_divider());
        }
        if let Some(brand) = brand {
            start = start.child(brand);
        }
        if !start_trailing.__rendered().is_empty() {
            start = start.child(start_trailing);
        }
        if !extra_start.__rendered().is_empty() {
            start = start.child(extra_start);
        }

        let mut header = HtmlHeader::new()
            .class(ElementKind::PANEL_TOPBAR.default_classes())
            .child(start.to_html());
        if let Some(center) = center {
            header = header.child(center);
        }
        let end = self
            .page
            .render_topbar_end(ctx, ElementKind::PANEL_TOPBAR_END.default_classes());
        wrap_shell(
            ctx,
            ShellHook::TopbarBefore,
            header.child(end).to_html(),
            ShellHook::TopbarAfter,
        )
    }

    /// 供 `AppLayout` 与 `PanelLayout` 共用的主内容区渲染（前置面包屑 + `SubNavigation` + `PageLayout::render_main`）。
    pub(super) fn render_content(&self, ctx: &ClosureCtx<'_>, before_subnav: Html) -> Html {
        let sub_nav = self
            .sub_navigation
            .as_ref()
            .map(|nav| nav.render_with_context(ctx))
            .unwrap_or_default();
        let leading = Html::fragment([before_subnav, sub_nav]);
        self.page.render_main(
            ctx,
            ElementKind::PANEL_CONTENT.default_classes(),
            ElementKind::PANEL_CONTENT_INNER.default_classes(),
            leading,
        )
    }

    pub(super) fn app_launcher_resolved(&self, ctx: &ClosureCtx<'_>) -> Option<(String, String)> {
        let (url, label) = self.app_launcher.as_ref()?;
        let url = url.get(ctx);
        if url.is_empty() || !crate::sdui::url::is_safe_href(&url) {
            return None;
        }
        Some((url, label.get(ctx)))
    }

    fn app_launcher_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let (url, label) = self.app_launcher_resolved(ctx)?;
        Some(
            HtmlA::new()
                .class("kxed-launcher-trigger")
                .href(url)
                .aria("label", &label)
                .attr("title", &label)
                .data("livecell-external", "true")
                .child(crate::sdui::icons::app_launcher())
                .to_html(),
        )
    }

    fn topbar_divider() -> Html {
        HtmlSpan::new()
            .class("kxed-topbar-divider")
            .aria("hidden", "true")
            .to_html()
    }

    fn back_link_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let (label, href) = self.back_link.as_ref()?;
        let label = label.get(ctx);
        let href = href.get(ctx);
        if href.is_empty() || !crate::sdui::url::is_safe_href(&href) {
            return None;
        }
        Some(
            HtmlA::new()
                .class("kxed-button kxed-color-default kxed-app-back kxed-account-back")
                .data("kxed-size", "sm")
                .href(href)
                .child(
                    HtmlSpan::new()
                        .class("kxed-app-back-icon")
                        .aria("hidden", "true")
                        .child(crate::sdui::icons::arrow_left())
                        .to_html(),
                )
                .child(Html::text(&label))
                .to_html(),
        )
    }
}

impl Default for AppLayout {
    fn default() -> Self {
        Self::make()
    }
}
