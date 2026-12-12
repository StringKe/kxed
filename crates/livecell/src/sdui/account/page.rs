//! 简单页面壳：一块居中的面板，装品牌标识、标题、正文 schema 与页脚。登录与 TOTP 这类只有一张表单的页面用它，不需要侧边栏与顶栏。

use crate::hooks::{HookPayload, PageHook};
use crate::sdui::account::assets::page_assets;
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::sdui::{push_assets, view, Assets, Lazy, RenderSink, RenderSsr};

pub struct SimplePage {
    wide: bool,
    heading: Option<Closure<String>>,
    subheading: Option<Closure<String>>,
    brand: Option<SchemaNode>,
    schema: SchemaSource,
    children: Vec<SchemaNode>,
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
    pub fn brand(mut self, brand: impl SchemaComponent) -> Self {
        self.brand = Some(SchemaNode::component(brand));
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn child(mut self, child: impl SchemaComponent) -> Self {
        self.children.push(SchemaNode::component(child));
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.children.extend(children);
        self
    }

    /// 面板底部的次要内容，通常是回到其他认证入口的链接。
    pub fn footer(mut self, footer: impl IntoSchema) -> Self {
        self.footer = Some(footer.into_schema());
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        push_assets(sink, &self.assets);
        let render_ctx = ctx.render_ctx();
        let page_class = ElementKind::SIMPLE_PAGE.default_classes();
        let panel_class = ElementKind::SIMPLE_PAGE_PANEL.default_classes();
        let width = self.wide.then_some("wide");
        let brand_class = ElementKind::SIMPLE_PAGE_BRAND.default_classes();
        let heading_class = ElementKind::SIMPLE_PAGE_HEADING.default_classes();
        let subheading_class = ElementKind::SIMPLE_PAGE_SUBHEADING.default_classes();
        let body_class = ElementKind::SIMPLE_PAGE_BODY.default_classes();
        let footer_class = ElementKind::SIMPLE_PAGE_FOOTER.default_classes();
        let heading = self.heading.as_ref().map(|h| h.get(ctx));
        let heading_ref = heading.as_deref();
        let subheading = self.subheading.as_ref().map(|s| s.get(ctx));
        let subheading_ref = subheading.as_deref();
        view! {
            <main class={page_class}>
                <div class={panel_class} data-kxed-width={width}>
                    {Lazy::new(|s| {
                        if let Some(r) = render_ctx {
                            r.render_hook_to(PageHook::SimplePageStart, HookPayload::Page, s);
                        }
                    })}
                    @if let Some(brand) = &self.brand {
                        <div class={brand_class}>
                            {Lazy::new(|s| brand.render(ctx, s))}
                        </div>
                    }
                    @if let Some(heading) = heading_ref {
                        <h1 class={heading_class}>{heading}</h1>
                    }
                    @if let Some(subheading) = subheading_ref {
                        <p class={subheading_class}>{subheading}</p>
                    }
                    <div class={body_class}>
                        {Lazy::new(|s| {
                            self.schema.get(ctx).render(ctx, s);
                            for child in &self.children {
                                child.render(ctx, s);
                            }
                        })}
                    </div>
                    @if let Some(footer) = &self.footer {
                        <div class={footer_class}>
                            {Lazy::new(|s| footer.get(ctx).render(ctx, s))}
                        </div>
                    }
                    {Lazy::new(|s| {
                        if let Some(r) = render_ctx {
                            r.render_hook_to(PageHook::SimplePageEnd, HookPayload::Page, s);
                        }
                    })}
                </div>
            </main>
        }
        .render_to(sink);
    }
}
