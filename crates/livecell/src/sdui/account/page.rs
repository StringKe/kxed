//! 简单页面壳：一块居中的面板，装品牌标识、标题、正文 schema 与页脚。登录与 TOTP 这类只有一张表单的页面用它，不需要侧边栏与顶栏。

use crate::hooks::{HookPayload, PageHook};
use crate::sdui::account::assets::page_assets;
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    Schema, SchemaSource,
};
use crate::sdui::{Assets, Html, HtmlDiv, HtmlH1, HtmlMain, HtmlP, ToHtml};

pub struct SimplePage {
    wide: bool,
    heading: Option<Closure<String>>,
    subheading: Option<Closure<String>>,
    brand: Option<Closure<Html>>,
    schema: SchemaSource,
    children: Vec<Html>,
    footer: Option<SchemaSource>,
    assets: Assets,
}

impl SimplePage {
    pub fn make() -> Self {
        Self {
            wide: false,
            heading: None,
            subheading: None,
            brand: None,
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            footer: None,
            assets: page_assets(),
        }
    }

    component_asset_builders!(assets);

    /// 面板放宽到 44rem，入口页这类要并排放卡片的页面使用；登录与验证码页保持窄面板。
    pub fn wide(mut self) -> Self {
        self.wide = true;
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

    /// 面板顶部的品牌标识。内容由使用者给出，组件不内置任何图形。
    pub fn brand(mut self, brand: impl IntoClosure<Html>) -> Self {
        self.brand = Some(brand.into_closure());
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

    /// 面板底部的次要内容，通常是回到其他认证入口的链接。
    pub fn footer(mut self, footer: impl IntoSchema) -> Self {
        self.footer = Some(footer.into_schema());
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let render_ctx = ctx.render_ctx();
        let page_start = render_ctx
            .map(|r| r.render_hook(PageHook::SimplePageStart, HookPayload::Page))
            .unwrap_or_default();
        let page_end = render_ctx
            .map(|r| r.render_hook(PageHook::SimplePageEnd, HookPayload::Page))
            .unwrap_or_default();
        let mut panel = HtmlDiv::new()
            .class(ElementKind::SIMPLE_PAGE_PANEL.default_classes())
            .children(page_start);
        if self.wide {
            panel = panel.data("kxed-width", "wide");
        }
        if let Some(brand) = &self.brand {
            panel = panel.child(
                HtmlDiv::new()
                    .class(ElementKind::SIMPLE_PAGE_BRAND.default_classes())
                    .child(brand.get(ctx)),
            );
        }
        if let Some(heading) = &self.heading {
            panel = panel.child(
                HtmlH1::new()
                    .class(ElementKind::SIMPLE_PAGE_HEADING.default_classes())
                    .child(Html::text(&heading.get(ctx))),
            );
        }
        if let Some(subheading) = &self.subheading {
            panel = panel.child(
                HtmlP::new()
                    .class(ElementKind::SIMPLE_PAGE_SUBHEADING.default_classes())
                    .child(Html::text(&subheading.get(ctx))),
            );
        }
        panel = panel.child(
            HtmlDiv::new()
                .class(ElementKind::SIMPLE_PAGE_BODY.default_classes())
                .child(self.schema.get(ctx).render(ctx))
                .children(self.children.clone()),
        );
        if let Some(footer) = &self.footer {
            panel = panel.child(
                HtmlDiv::new()
                    .class(ElementKind::SIMPLE_PAGE_FOOTER.default_classes())
                    .child(footer.get(ctx).render(ctx)),
            );
        }
        panel = panel.children(page_end);
        HtmlMain::new()
            .class(ElementKind::SIMPLE_PAGE.default_classes())
            .child(panel)
            .to_html()
            .with_assets(&self.assets)
    }
}
