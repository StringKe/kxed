//! 通用应用/官网页壳：`Layout`（纯文档壳）之上的第一层语义骨架，面向官网、落地页、文档与公开页等非后台场景。
//! 结构为可选顶栏（`header`）+ 居中内容区（`main`）+ 可选页脚（`footer`）与内容宽度控制，不绑定后台用户菜单、业务侧栏或侧栏折叠状态。
//! `AppLayout` 直接内嵌并复用本结构的基础页壳能力，`PanelLayout` 再组合 `AppLayout`，形成 `Layout -> PageLayout -> AppLayout -> PanelLayout` 四层体系。

use super::brand::Brand;
use super::theme_switch::ThemeSwitch;
use super::width::ContentWidth;
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    Schema, SchemaSource,
};
use crate::sdui::{
    Assets, Html, HtmlA, HtmlDiv, HtmlFooter, HtmlH1, HtmlHeader, HtmlMain, HtmlP, ToHtml,
};

pub struct PageLayout {
    pub(super) brand: Option<Brand>,
    pub(super) header: bool,
    pub(super) fixed_header: bool,
    pub(super) header_start: Vec<Closure<Html>>,
    pub(super) header_center: Vec<Closure<Html>>,
    pub(super) header_end: Vec<Closure<Html>>,
    pub(super) theme_switch: Option<ThemeSwitch>,
    pub(super) heading: Option<Closure<String>>,
    pub(super) subheading: Option<Closure<String>>,
    pub(super) header_actions: Vec<Closure<Html>>,
    pub(super) width: ContentWidth,
    pub(super) base_path: Option<String>,
    pub(super) schema: SchemaSource,
    pub(super) children: Vec<Html>,
    pub(super) footer: Vec<Closure<Html>>,
    pub(super) assets: Assets,
}

impl PageLayout {
    pub fn make() -> Self {
        Self {
            brand: None,
            header: true,
            fixed_header: true,
            header_start: Vec::new(),
            header_center: Vec::new(),
            header_end: Vec::new(),
            theme_switch: None,
            heading: None,
            subheading: None,
            header_actions: Vec::new(),
            width: ContentWidth::default(),
            base_path: None,
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            footer: Vec::new(),
            assets: Assets::default().styles([
                crate::sdui::style!(file: "assets/panel.css"),
                crate::sdui::style!(file: "assets/panel-layouts.css"),
            ]),
        }
    }

    component_asset_builders!(assets);

    pub fn brand(mut self, brand: Brand) -> Self {
        self.brand = Some(brand);
        self
    }

    pub fn header_start(mut self, content: impl IntoClosure<Html>) -> Self {
        self.header_start.push(content.into_closure());
        self
    }

    pub fn header_center(mut self, content: impl IntoClosure<Html>) -> Self {
        self.header_center.push(content.into_closure());
        self
    }

    pub fn header_end(mut self, content: impl IntoClosure<Html>) -> Self {
        self.header_end.push(content.into_closure());
        self
    }

    pub fn without_header(mut self) -> Self {
        self.header = false;
        self
    }

    pub fn without_fixed_header(mut self) -> Self {
        self.fixed_header = false;
        self
    }

    pub fn theme_switch(mut self, switch: ThemeSwitch) -> Self {
        self.theme_switch = Some(switch);
        self
    }

    pub fn without_theme_switch(mut self) -> Self {
        self.theme_switch = None;
        self
    }

    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.heading = Some(heading.into_closure());
        self
    }

    pub fn subheading(mut self, subheading: impl IntoClosure<String>) -> Self {
        self.subheading = Some(subheading.into_closure());
        self
    }

    pub fn header_action(mut self, content: impl IntoClosure<Html>) -> Self {
        self.header_actions.push(content.into_closure());
        self
    }

    pub fn width(mut self, width: ContentWidth) -> Self {
        self.width = width;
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
        self.base_path = Some(base.into());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn footer(mut self, content: impl IntoClosure<Html>) -> Self {
        self.footer.push(content.into_closure());
        self
    }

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
    pub(super) fn skip_link(ctx: &ClosureCtx<'_>) -> Html {
        HtmlA::new()
            .class("kxed-sr-only-focusable")
            .href("#kxed-main-content")
            .child(Html::text(&ctx.sdui("sdui-panel-skip-to-content")))
            .to_html()
    }

    /// 按页标题与品牌名组合文档标题，供 `data-kxed-title` 同步浏览器标签页标题。
    pub(super) fn document_title(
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
    pub(super) fn render_topbar_end(&self, ctx: &ClosureCtx<'_>, class: &str) -> Html {
        let mut end = HtmlDiv::new()
            .class(class)
            .child(slots(&self.header_end, ctx));
        if let Some(switch) = &self.theme_switch {
            end = end.child(switch.render_with_context(ctx));
        }
        end.to_html()
    }

    /// 供 `PageLayout` / `AppLayout` / `PanelLayout` 共用的主内容区底座（内容宽度、前置导航、页头、Schema 与子元素）。
    pub(super) fn render_main(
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

    pub(super) fn page_heading_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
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

impl Default for PageLayout {
    fn default() -> Self {
        Self::make()
    }
}

pub(super) fn slots(slots: &[Closure<Html>], ctx: &ClosureCtx<'_>) -> Html {
    Html::fragment(slots.iter().map(|slot| slot.get(ctx)))
}
