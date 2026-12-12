use super::PageLayout;
use crate::hooks::{PageHook, ShellHook};
use crate::sdui::panel::hook_slots::{
    has_inner_page, render_footer_with_hooks, render_page_header_with_hooks, render_page_hook,
    render_shell_hook, shell_hook_string, wrap_brand_in_topbar, wrap_shell,
};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaNode};
use crate::sdui::{
    push_assets, render_with_assets, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr,
};

impl PageLayout {
    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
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
        sink.buf.push_static("<div");
        root_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        Self::render_skip_link(ctx, sink);
        render_shell_hook(ctx, ShellHook::LayoutStart, sink);
        self.render_header(ctx, sink);
        self.render_main(
            ctx,
            "kxed-page-main",
            "kxed-page-content-inner",
            PreEscaped(""),
            sink,
        );
        self.render_footer(ctx, sink);
        render_shell_hook(ctx, ShellHook::LayoutEnd, sink);
        sink.buf.push_static("</div>");
        push_assets(sink, &self.assets);
    }

    /// 供 `PageLayout` / `AppLayout` / `PanelLayout` 共用的无障碍「跳到正文」链接。
    pub(in crate::sdui::panel) fn render_skip_link(
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        sink.buf
            .push_static("<a class=\"kxed-sr-only-focusable\" href=\"#kxed-main-content\">");
        sink.buf
            .push_escaped(&ctx.sdui("sdui-panel-skip-to-content"));
        sink.buf.push_static("</a>");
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
        sink.buf.push_static("<div class=\"");
        sink.buf.push_attr_escaped(class);
        sink.buf.push_static("\">");
        render_shell_hook(ctx, ShellHook::TopbarEndStart, sink);
        render_slots(&self.header_end, ctx, sink);
        if let Some(switch) = &self.theme_switch {
            switch.render_with_context(ctx, sink);
        }
        render_shell_hook(ctx, ShellHook::TopbarEnd, sink);
        sink.buf.push_static("</div>");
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
        sink.buf
            .push_static("<main id=\"kxed-main-content\" tabindex=\"-1\" class=\"");
        sink.buf.push_attr_escaped(main_class);
        sink.buf.push_static("\"><div class=\"");
        sink.buf.push_attr_escaped(inner_class);
        sink.buf.push_static("\" data-kxed-content-width=\"");
        sink.buf.push_attr_escaped(self.width.name());
        sink.buf.push_static("\">");
        leading.render_to(sink);
        render_page_hook(ctx, PageHook::ContentBefore, sink);
        let own_page = !has_inner_page(ctx);
        if own_page {
            render_page_hook(ctx, PageHook::PageStart, sink);
        }
        self.render_page_heading(ctx, sink);
        self.schema.get(ctx).render(ctx, sink);
        render_slots(&self.children, ctx, sink);
        if own_page {
            render_page_hook(ctx, PageHook::PageEnd, sink);
        }
        render_page_hook(ctx, PageHook::ContentAfter, sink);
        sink.buf.push_static("</div></main>");
    }

    pub(in crate::sdui::panel) fn render_page_heading(
        &self,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let heading = self.heading.as_ref().map(|h| h.get(ctx));
        let subheading = self.subheading.as_ref().map(|s| s.get(ctx));
        let (actions_html, actions_assets) = render_slots_with_assets(&self.header_actions, ctx);
        if heading.is_none() && subheading.is_none() && actions_html.is_empty() {
            sink.assets.extend_assets(&actions_assets);
            return;
        }
        let titles = Lazy(|sink: &mut RenderSink<'_>| {
            sink.buf.push_static("<div>");
            if let Some(h) = &heading {
                sink.buf.push_static("<h1 class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_HEADING.default_classes());
                sink.buf.push_static("\">");
                sink.buf.push_escaped(h);
                sink.buf.push_static("</h1>");
            }
            if let Some(s) = &subheading {
                sink.buf.push_static("<p class=\"");
                sink.buf
                    .push_attr_escaped(ElementKind::PANEL_SUBHEADING.default_classes());
                sink.buf.push_static("\">");
                sink.buf.push_escaped(s);
                sink.buf.push_static("</p>");
            }
            sink.buf.push_static("</div>");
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
        wrap_shell(
            ctx,
            ShellHook::TopbarBefore,
            ShellHook::TopbarAfter,
            sink,
            |sink| {
                sink.buf
                    .push_static("<header class=\"kxed-page-header\"><div class=\"kxed-page-header-inner\"><div class=\"kxed-page-header-start\">");
                if let Some((hook_html, hook_assets)) = &hook_start {
                    sink.buf.push_raw(hook_html);
                    sink.assets.extend_assets(hook_assets);
                }
                if let Some(brand) = &self.brand {
                    wrap_brand_in_topbar(ctx, sink, |s| brand.render_with_context(ctx, s));
                }
                sink.buf.push_raw(&start_html);
                sink.assets.extend_assets(&start_assets);
                sink.buf.push_static("</div>");
                if has_center {
                    sink.buf
                        .push_static("<div class=\"kxed-page-header-center\">");
                    sink.buf.push_raw(&center_html);
                    sink.buf.push_static("</div>");
                }
                sink.assets.extend_assets(&center_assets);
                sink.buf
                    .push_static("<div class=\"kxed-page-header-end\">");
                render_shell_hook(ctx, ShellHook::TopbarEndStart, sink);
                sink.buf.push_raw(&end_html);
                sink.assets.extend_assets(&end_assets);
                if let Some(switch) = &self.theme_switch {
                    switch.render_with_context(ctx, sink);
                }
                render_shell_hook(ctx, ShellHook::TopbarEnd, sink);
                sink.buf.push_static("</div></div></header>");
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
