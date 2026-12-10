use super::PageLayout;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlA, HtmlDiv, HtmlFooter, HtmlH1, HtmlHeader, HtmlMain, HtmlP, ToHtml};

impl PageLayout {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut root = HtmlDiv::new()
            .class("kxed-page-layout")
            .data("kxed-layout", "page")
            .data(
                "kxed-header",
                if self.fixed_header { "fixed" } else { "static" },
            )
            .data("kxed-content", self.width.name())
            .attr("style", self.width.style())
            .child(Self::skip_link(ctx));
        if let Some(base) = &self.base_path {
            root = root.data("livecell-base", base);
        }
        if let Some(doc_title) = self.document_title(ctx, None) {
            root = root.data("kxed-title", doc_title);
        }
        if let Some(header) = self.header_html(ctx) {
            root = root.child(header);
        }
        root = root.child(self.render_main(
            ctx,
            "kxed-page-main",
            "kxed-page-content-inner",
            Html::default(),
        ));
        if let Some(footer) = self.footer_html(ctx) {
            root = root.child(footer);
        }
        root.to_html().with_assets(&self.assets)
    }

    /// 供 `PageLayout` / `AppLayout` / `PanelLayout` 共用的无障碍「跳到正文」链接。
    pub(in crate::sdui::panel) fn skip_link(ctx: &ClosureCtx<'_>) -> Html {
        HtmlA::new()
            .class("kxed-sr-only-focusable")
            .href("#kxed-main-content")
            .child(Html::text(&ctx.sdui("sdui-panel-skip-to-content")))
            .to_html()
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

    /// 供 `AppLayout` / `PanelLayout` 共用的顶栏右侧工具区（自定义 `topbar_end`/`header_end` + 暗色切换）。
    pub(in crate::sdui::panel) fn render_topbar_end(
        &self,
        ctx: &ClosureCtx<'_>,
        class: &str,
    ) -> Html {
        let mut end = HtmlDiv::new()
            .class(class)
            .child(slots(&self.header_end, ctx));
        if let Some(switch) = &self.theme_switch {
            end = end.child(switch.render_with_context(ctx));
        }
        end.to_html()
    }

    /// 供 `PageLayout` / `AppLayout` / `PanelLayout` 共用的主内容区底座（内容宽度、前置导航、页头、Schema 与子元素）。
    pub(in crate::sdui::panel) fn render_main(
        &self,
        ctx: &ClosureCtx<'_>,
        main_class: &str,
        inner_class: &str,
        leading: Html,
    ) -> Html {
        let mut inner = HtmlDiv::new()
            .class(inner_class)
            .data("kxed-content-width", self.width.name());
        if !leading.__rendered().is_empty() {
            inner = inner.child(leading);
        }
        if let Some(header) = self.page_heading_html(ctx) {
            inner = inner.child(header);
        }
        inner = inner
            .child(self.schema.get(ctx).render(ctx))
            .children(self.children.clone());
        HtmlMain::new()
            .id("kxed-main-content")
            .tabindex(-1)
            .class(main_class)
            .child(inner.to_html())
            .to_html()
    }

    pub(in crate::sdui::panel) fn page_heading_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let heading = self.heading.as_ref().map(|h| {
            HtmlH1::new()
                .class(ElementKind::PANEL_HEADING.default_classes())
                .child(Html::text(&h.get(ctx)))
                .to_html()
        });
        let subheading = self.subheading.as_ref().map(|s| {
            HtmlP::new()
                .class(ElementKind::PANEL_SUBHEADING.default_classes())
                .child(Html::text(&s.get(ctx)))
                .to_html()
        });
        let actions = slots(&self.header_actions, ctx);
        if heading.is_none() && subheading.is_none() && actions.__rendered().is_empty() {
            return None;
        }
        let titles = HtmlDiv::new()
            .children(heading.into_iter().chain(subheading))
            .to_html();
        let mut header = HtmlHeader::new()
            .class(ElementKind::PANEL_HEADER.default_classes())
            .child(titles);
        if !actions.__rendered().is_empty() {
            header = header.child(
                HtmlDiv::new()
                    .class(ElementKind::PANEL_HEADER_ACTIONS.default_classes())
                    .child(actions)
                    .to_html(),
            );
        }
        Some(header.to_html())
    }

    fn header_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        if !self.header {
            return None;
        }
        let start_slots = slots(&self.header_start, ctx);
        let center_slots = slots(&self.header_center, ctx);
        let end_slots = slots(&self.header_end, ctx);
        let has_start = self.brand.is_some() || !start_slots.__rendered().is_empty();
        let has_center = !center_slots.__rendered().is_empty();
        let has_end = !end_slots.__rendered().is_empty() || self.theme_switch.is_some();
        if !has_start && !has_center && !has_end {
            return None;
        }
        let mut inner = HtmlDiv::new().class("kxed-page-header-inner");
        let mut start = HtmlDiv::new().class("kxed-page-header-start");
        if let Some(brand) = &self.brand {
            start = start.child(brand.render_with_context(ctx));
        }
        start = start.child(start_slots);
        inner = inner.child(start.to_html());
        if has_center {
            inner = inner.child(
                HtmlDiv::new()
                    .class("kxed-page-header-center")
                    .child(center_slots)
                    .to_html(),
            );
        }
        inner = inner.child(self.render_topbar_end(ctx, "kxed-page-header-end"));
        Some(
            HtmlHeader::new()
                .class("kxed-page-header")
                .child(inner.to_html())
                .to_html(),
        )
    }

    fn footer_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let content = slots(&self.footer, ctx);
        if content.__rendered().is_empty() {
            return None;
        }
        Some(
            HtmlFooter::new()
                .class("kxed-page-footer")
                .child(
                    HtmlDiv::new()
                        .class("kxed-page-footer-inner")
                        .child(content)
                        .to_html(),
                )
                .to_html(),
        )
    }
}

pub(in crate::sdui::panel) fn slots(slots: &[Closure<Html>], ctx: &ClosureCtx<'_>) -> Html {
    Html::fragment(slots.iter().map(|slot| slot.get(ctx)))
}
