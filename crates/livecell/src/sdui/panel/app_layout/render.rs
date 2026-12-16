//! `AppLayout` 的顶栏、主内容区与页面壳渲染。

use super::AppLayout;
use crate::hooks::ShellHook;
use crate::sdui::panel::hook_slots::{render_shell_hook, wrap_brand_in_topbar, wrap_shell};
use crate::sdui::panel::page_layout::{render_slots_with_assets, PageLayout};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaNode};
use crate::sdui::{
    push_assets, render_with_assets, view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink,
    RenderSsr,
};

impl AppLayout {
    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_ui_extras(sink);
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
    pub(in crate::sdui::panel) fn render_topbar(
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
    pub(in crate::sdui::panel) fn render_content(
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

    pub(in crate::sdui::panel) fn app_launcher_resolved(
        &self,
        ctx: &ClosureCtx<'_>,
    ) -> Option<(String, String)> {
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
                class="kxed-button kxed-button-default kxed-app-back kxed-account-back"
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
