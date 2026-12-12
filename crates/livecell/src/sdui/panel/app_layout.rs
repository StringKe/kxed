//! 登录后无侧栏应用页壳（位于 `PageLayout` 与 `PanelLayout` 之间），供 `/account/*` 等无侧栏单页使用。
//! 顶栏承载品牌、返回入口与右侧工具条，正文居中并支持 `SubNavigation`；`PanelLayout` 直接组合本结构复用顶栏与主内容区。

use super::brand::Brand;
use super::hook_slots::{render_shell_hook, wrap_brand_in_topbar, wrap_shell};
use super::page_layout::{render_slots_with_assets, PageLayout};
use super::subnav::SubNavigation;
use super::theme_switch::ThemeSwitch;
use super::width::ContentWidth;
use crate::hooks::ShellHook;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema, SchemaComponent, SchemaNode,
};
use crate::sdui::{
    push_assets, render_with_assets, view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink,
    RenderSsr, Script, Style,
};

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

    pub fn topbar_start(mut self, content: impl SchemaComponent) -> Self {
        self.page = self.page.header_start(content);
        self
    }

    pub fn topbar_end(mut self, content: impl SchemaComponent) -> Self {
        self.page = self.page.header_end(content);
        self
    }

    pub fn header_action(mut self, content: impl SchemaComponent) -> Self {
        self.page = self.page.header_action(content);
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.page = self.page.schema(schema);
        self
    }

    pub fn child(mut self, child: impl SchemaComponent) -> Self {
        self.page = self.page.child(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.page = self.page.children(children);
        self
    }

    pub fn footer(mut self, content: impl SchemaComponent) -> Self {
        self.page = self.page.footer(content);
        self
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut root_attrs = AttrBag::new()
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
            .attr("style", self.page.width.style());
        if let Some(base) = &self.page.base_path {
            root_attrs = root_attrs.data("livecell-base", base);
        }
        if let Some(doc_title) = self.page.document_title(ctx, None) {
            root_attrs = root_attrs.data("kxed-title", doc_title);
        }
        let main_class = ElementKind::PANEL_MAIN.default_classes();
        view! {
            <div ..&root_attrs>
                {Lazy::new(|s| {
                    PageLayout::render_skip_link(ctx, s);
                    render_shell_hook(ctx, ShellHook::LayoutStart, s);
                    self.render_topbar(
                        ctx,
                        PreEscaped(""),
                        None,
                        PreEscaped(""),
                        None::<PreEscaped<&'static str>>,
                        true,
                        s,
                    );
                })}
                <div class={main_class}>
                    {Lazy::new(|s| {
                        self.render_content(ctx, PreEscaped(""), s);
                        self.page.render_footer(ctx, s);
                    })}
                </div>
                {Lazy::new(|s| {
                    render_shell_hook(ctx, ShellHook::LayoutEnd, s);
                })}
            </div>
        }
        .render_to(sink);
        push_assets(sink, &self.page.assets);
    }

    /// 供 `AppLayout` 与 `PanelLayout` 共用的统一顶栏渲染：左侧排布启动器、返回、应用切换器、品牌与前置槽，中间放主导航，右侧复用 `PageLayout::render_topbar_end`。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_topbar(
        &self,
        ctx: &ClosureCtx<'_>,
        start_leading: impl RenderSsr,
        app_switcher: Option<&SchemaNode>,
        start_trailing: impl RenderSsr,
        center: Option<impl RenderSsr>,
        include_brand: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let (leading_html, leading_assets) = render_with_assets(|s| start_leading.render_to(s));
        let switcher = app_switcher.and_then(|node| {
            let (html, assets) = render_with_assets(|s| node.render(ctx, s));
            if html.is_empty() {
                sink.assets.extend_assets(&assets);
                None
            } else {
                Some((html, assets))
            }
        });
        let (trailing_html, trailing_assets) = render_with_assets(|s| start_trailing.render_to(s));
        let (extra_start_html, extra_start_assets) =
            render_slots_with_assets(&self.page.header_start, ctx);
        let center_rendered = center.map(|c| render_with_assets(|s| c.render_to(s)));

        let launcher = self.app_launcher_resolved(ctx);
        let back = self.back_link_resolved(ctx);
        let has_brand = include_brand && switcher.is_none() && self.page.brand.is_some();
        let has_trailing = !trailing_html.is_empty() || !extra_start_html.is_empty();
        let has_center = center_rendered
            .as_ref()
            .is_some_and(|(html, _)| !html.is_empty());
        let has_launcher_or_back = launcher.is_some() || back.is_some();
        let divider_after_controls = if switcher.is_some() {
            has_center || has_trailing
        } else {
            has_launcher_or_back && (has_brand || has_center || has_trailing)
        };

        let topbar_class = ElementKind::PANEL_TOPBAR.default_classes();
        let topbar_start_class = ElementKind::PANEL_TOPBAR_START.default_classes();
        let topbar_end_class = ElementKind::PANEL_TOPBAR_END.default_classes();
        wrap_shell(
            ctx,
            ShellHook::TopbarBefore,
            ShellHook::TopbarAfter,
            sink,
            |sink| {
                view! {
                    <header class={topbar_class}>
                        <div class={topbar_start_class}>
                            {Lazy::new(|s| {
                                if !leading_html.is_empty() {
                                    s.buf.push_raw(&leading_html);
                                }
                                s.assets.extend_assets(&leading_assets);
                                render_shell_hook(ctx, ShellHook::TopbarStart, s);
                                if let Some((url, label)) = &launcher {
                                    Self::render_app_launcher(url, label, s);
                                }
                                if let Some((label, href)) = &back {
                                    Self::render_back_link(label, href, s);
                                }
                                if let Some((switcher_html, switcher_assets)) = &switcher {
                                    s.buf.push_raw(switcher_html);
                                    s.assets.extend_assets(switcher_assets);
                                }
                                if divider_after_controls {
                                    Self::render_topbar_divider(s);
                                }
                                if has_brand {
                                    if let Some(brand) = &self.page.brand {
                                        wrap_brand_in_topbar(ctx, s, |inner| {
                                            brand.render_with_context(ctx, inner)
                                        });
                                    }
                                }
                                if !trailing_html.is_empty() {
                                    s.buf.push_raw(&trailing_html);
                                }
                                s.assets.extend_assets(&trailing_assets);
                                if !extra_start_html.is_empty() {
                                    s.buf.push_raw(&extra_start_html);
                                }
                                s.assets.extend_assets(&extra_start_assets);
                            })}
                        </div>
                        {Lazy::new(|s| {
                            if let Some((center_html, center_assets)) = &center_rendered {
                                s.buf.push_raw(center_html);
                                s.assets.extend_assets(center_assets);
                            }
                            self.page.render_topbar_end(ctx, topbar_end_class, s);
                        })}
                    </header>
                }
                .render_to(sink);
            },
        );
    }

    /// 供 `AppLayout` 与 `PanelLayout` 共用的主内容区渲染（前置面包屑 + `SubNavigation` + `PageLayout::render_main`）。
    pub(super) fn render_content(
        &self,
        ctx: &ClosureCtx<'_>,
        before_subnav: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let leading = Lazy(|s: &mut RenderSink<'_>| {
            before_subnav.render_to(s);
            if let Some(nav) = &self.sub_navigation {
                nav.render_with_context(ctx, s);
            }
        });
        self.page.render_main(
            ctx,
            ElementKind::PANEL_CONTENT.default_classes(),
            ElementKind::PANEL_CONTENT_INNER.default_classes(),
            leading,
            sink,
        );
    }

    pub(super) fn app_launcher_resolved(&self, ctx: &ClosureCtx<'_>) -> Option<(String, String)> {
        let (url, label) = self.app_launcher.as_ref()?;
        let url = url.get(ctx);
        if url.is_empty() || !crate::sdui::url::is_safe_href(&url) {
            return None;
        }
        Some((url, label.get(ctx)))
    }

    fn back_link_resolved(&self, ctx: &ClosureCtx<'_>) -> Option<(String, String)> {
        let (label, href) = self.back_link.as_ref()?;
        let label = label.get(ctx);
        let href = href.get(ctx);
        if href.is_empty() || !crate::sdui::url::is_safe_href(&href) {
            return None;
        }
        Some((label, href))
    }

    fn render_app_launcher(url: &str, label: &str, sink: &mut RenderSink<'_>) {
        view! {
            <a
                class="kxed-launcher-trigger"
                href={url}
                aria-label={label}
                title={label}
                data-livecell-external="true"
            >
                {crate::sdui::icons::app_launcher()}
            </a>
        }
        .render_to(sink);
    }

    fn render_topbar_divider(sink: &mut RenderSink<'_>) {
        view! {
            <span class="kxed-topbar-divider" aria-hidden="true"></span>
        }
        .render_to(sink);
    }

    fn render_back_link(label: &str, href: &str, sink: &mut RenderSink<'_>) {
        view! {
            <a
                class="kxed-button kxed-color-default kxed-app-back kxed-account-back"
                data-kxed-size="sm"
                href={href}
            >
                <span class="kxed-app-back-icon" aria-hidden="true">
                    {crate::sdui::icons::arrow_left()}
                </span>
                {label}
            </a>
        }
        .render_to(sink);
    }
}

impl Default for AppLayout {
    fn default() -> Self {
        Self::make()
    }
}
