use super::PageLayout;
use crate::hooks::{PageHook, ShellHook};
use crate::sdui::panel::hook_slots::{
    has_inner_page, render_footer_with_hooks, render_page_header_with_hooks, render_page_hook,
    render_shell_hook, shell_hook_string, wrap_brand_in_topbar, wrap_shell,
};
use crate::sdui::schema::{ClosureCtx, ElementKind, PositionDefault, SchemaNode};
use crate::sdui::{
    push_assets, render_with_assets, view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink,
    RenderSsr,
};

impl PageLayout {
    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_ui_extras(sink);
        let mut root_attrs = AttrBag::new()
            .class("kxed-page-layout")
            .data("kxed-layout", "page")
            .data(
                "kxed-header",
                if self.fixed_header { "fixed" } else { "static" },
            )
            .data("kxed-content", self.width.name())
            .attr("style", self.width.style());
        if let Some(base) = &self.base_path {
            root_attrs = root_attrs.data("livecell-base", base);
        }
        if let Some(doc_title) = self.document_title(ctx, None) {
            root_attrs = root_attrs.data("kxed-title", doc_title);
        }
        view! {
            <div ..&root_attrs>
                {Lazy::new(|s| {
                    Self::render_skip_link(ctx, s);
                    render_shell_hook(ctx, ShellHook::LayoutStart, s);
                    self.render_header(ctx, s);
                    self.render_main(
                        ctx,
                        "kxed-page-main",
                        "kxed-page-content-inner",
                        PreEscaped(""),
                        s,
                    );
                    self.render_footer(ctx, s);
                    render_shell_hook(ctx, ShellHook::LayoutEnd, s);
                })}
            </div>
        }
        .render_to(sink);
        push_assets(sink, &self.assets);
    }

    /// 供 `PageLayout` / `AppLayout` / `PanelLayout` 共用的无障碍「跳到正文」链接。
    pub(in crate::sdui::panel) fn render_skip_link(
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let label = ctx.sdui("sdui-panel-skip-to-content");
        view! {
            <a class="kxed-sr-only-focusable" href="#kxed-main-content">{&label}</a>
        }
        .render_to(sink);
    }

    /// 按页标题与品牌名组合文档标题，供 `data-kxed-title` 同步浏览器标签页标题。
    pub(in crate::sdui::panel) fn document_title(
        &self,
        ctx: &ClosureCtx<'_>,
        override_title: Option<&str>,
    ) -> Option<String> {
        let owned = if override_title.is_none() {
            self.heading.as_ref().map(|t| t.get(ctx))
        } else {
            None
        };
        let page_title = override_title.or(owned.as_deref());
        let brand_name = self.brand.as_ref().map(|b| b.name_text(ctx));
        crate::page::format_document_title(page_title, brand_name.as_deref())
    }

    /// 供 `AppLayout` / `PanelLayout` 共用的顶栏右侧工具区（`TopbarEndStart` + 自定义 `topbar_end`/`header_end` + 暗色切换 + `TopbarEnd`）。
    pub(in crate::sdui::panel) fn render_topbar_end(
        &self,
        ctx: &ClosureCtx<'_>,
        class: &str,
        sink: &mut RenderSink<'_>,
    ) {
        view! {
            <div class={class}>
                {Lazy::new(|s| {
                    render_shell_hook(ctx, ShellHook::TopbarEndStart, s);
                    render_slots(&self.header_end, ctx, s);
                    if let Some(switch) = &self.theme_switch {
                        switch.render_with_context(ctx, s);
                    }
                    render_shell_hook(ctx, ShellHook::TopbarEnd, s);
                })}
            </div>
        }
        .render_to(sink);
    }

    /// 供 `PageLayout` / `AppLayout` / `PanelLayout` 共用的主内容区底座（内容宽度、前置导航、页头、Schema 与子元素）。
    pub(in crate::sdui::panel) fn render_main(
        &self,
        ctx: &ClosureCtx<'_>,
        main_class: &str,
        inner_class: &str,
        leading: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let width_name = self.width.name();
        let form_width = self.narrow_forms.then_some("narrow");
        let own_page = !has_inner_page(ctx);
        let leading_ref = &leading;
        view! {
            <main id="kxed-main-content" tabindex="-1" class={main_class}>
                <div class={inner_class} data-kxed-content-width={width_name} data-kxed-form-width={form_width}>
                    {leading_ref}
                    {Lazy::new(|s| {
                        render_page_hook(ctx, PageHook::ContentBefore, s);
                        if own_page {
                            render_page_hook(ctx, PageHook::PageStart, s);
                        }
                        self.render_page_heading(ctx, s);
                        self.schema.get(ctx).render(ctx, s);
                        render_slots(&self.children, ctx, s);
                        if own_page {
                            render_page_hook(ctx, PageHook::PageEnd, s);
                        }
                        render_page_hook(ctx, PageHook::ContentAfter, s);
                    })}
                </div>
            </main>
        }
        .render_to(sink);
    }

    pub(in crate::sdui::panel) fn render_page_heading(
        &self,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let heading = self.heading.as_ref().map(|h| h.get(ctx));
        let subheading = self.subheading.as_ref().map(|s| s.get(ctx));
        let actions_ctx = ctx.at_position(PositionDefault::PAGE_HEADER);
        let (actions_html, actions_assets) =
            render_slots_with_assets(&self.header_actions, &actions_ctx);
        if heading.is_none() && subheading.is_none() && actions_html.is_empty() {
            sink.assets.extend_assets(&actions_assets);
            return;
        }
        let heading_ref = heading.as_deref();
        let subheading_ref = subheading.as_deref();
        let heading_class = ElementKind::PANEL_HEADING.default_classes();
        let subheading_class = ElementKind::PANEL_SUBHEADING.default_classes();
        let titles = Lazy(|sink: &mut RenderSink<'_>| {
            view! {
                <div>
                    @if let Some(h) = heading_ref {
                        <h1 class={heading_class}>{h}</h1>
                    }
                    @if let Some(s) = subheading_ref {
                        <p class={subheading_class}>{s}</p>
                    }
                </div>
            }
            .render_to(sink);
        });
        let actions = Lazy(|sink: &mut RenderSink<'_>| {
            sink.buf.push_raw(&actions_html);
            sink.assets.extend_assets(&actions_assets);
        });
        render_page_header_with_hooks(ctx, titles, actions, sink);
    }

    fn render_header(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.header {
            return;
        }
        let hook_start = shell_hook_string(ctx, ShellHook::TopbarStart);
        let (start_html, start_assets) = render_slots_with_assets(&self.header_start, ctx);
        let (center_html, center_assets) = render_slots_with_assets(&self.header_center, ctx);
        let (end_html, end_assets) = render_slots_with_assets(&self.header_end, ctx);
        let has_start = self.brand.is_some() || hook_start.is_some() || !start_html.is_empty();
        let has_center = !center_html.is_empty();
        let has_end = !end_html.is_empty()
            || self.theme_switch.is_some()
            || ctx.render_ctx().is_some_and(|r| {
                r.has_hook(ShellHook::TopbarEndStart) || r.has_hook(ShellHook::TopbarEnd)
            });
        if !has_start && !has_center && !has_end {
            sink.assets.extend_assets(&start_assets);
            sink.assets.extend_assets(&center_assets);
            sink.assets.extend_assets(&end_assets);
            return;
        }
        let hook_start_ref = hook_start.as_ref();
        let start_html_ref = start_html.as_str();
        let start_assets_ref = &start_assets;
        let center_html_ref = center_html.as_str();
        let center_assets_ref = &center_assets;
        let end_html_ref = end_html.as_str();
        let end_assets_ref = &end_assets;
        wrap_shell(
            ctx,
            ShellHook::TopbarBefore,
            ShellHook::TopbarAfter,
            sink,
            |sink| {
                view! {
                    <header class="kxed-page-header">
                        <div class="kxed-page-header-inner">
                            <div class="kxed-page-header-start">
                                {Lazy::new(|s| {
                                    if let Some((hook_html, hook_assets)) = hook_start_ref {
                                        s.buf.push_raw(hook_html);
                                        s.assets.extend_assets(hook_assets);
                                    }
                                    if let Some(brand) = &self.brand {
                                        wrap_brand_in_topbar(ctx, s, |inner| {
                                            brand.render_with_context(ctx, inner)
                                        });
                                    }
                                    s.buf.push_raw(start_html_ref);
                                    s.assets.extend_assets(start_assets_ref);
                                })}
                            </div>
                            @if has_center {
                                <div class="kxed-page-header-center">
                                    {PreEscaped(center_html_ref)}
                                </div>
                            }
                            <div class="kxed-page-header-end">
                                {Lazy::new(|s| {
                                    s.assets.extend_assets(center_assets_ref);
                                    render_shell_hook(ctx, ShellHook::TopbarEndStart, s);
                                    s.buf.push_raw(end_html_ref);
                                    s.assets.extend_assets(end_assets_ref);
                                    if let Some(switch) = &self.theme_switch {
                                        switch.render_with_context(ctx, s);
                                    }
                                    render_shell_hook(ctx, ShellHook::TopbarEnd, s);
                                })}
                            </div>
                        </div>
                    </header>
                }
                .render_to(sink);
            },
        );
    }

    pub(in crate::sdui::panel) fn render_footer(
        &self,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        render_footer_with_hooks(
            ctx,
            Lazy(|s: &mut RenderSink<'_>| render_slots(&self.footer, ctx, s)),
            sink,
        );
    }
}

pub(in crate::sdui::panel) fn render_slots(
    slots: &[SchemaNode],
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    for slot in slots {
        slot.render(ctx, sink);
    }
}

pub(in crate::sdui::panel) fn render_slots_with_assets(
    slots: &[SchemaNode],
    ctx: &ClosureCtx<'_>,
) -> (String, crate::kxed_view::Assets) {
    render_with_assets(|sink| render_slots(slots, ctx, sink))
}
