//! 简单页面壳：一块居中的面板，装品牌标识、标题、正文 schema 与页脚。登录与 TOTP 这类只有一张表单的页面用它，不需要侧边栏与顶栏。

use crate::hooks::{HookPayload, PageHook};
use crate::sdui::account::assets::page_assets;
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema,
    Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::sdui::{push_assets, Assets, RenderSink};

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
        sink.buf.push_static("<main class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::SIMPLE_PAGE.default_classes());
        sink.buf.push_static("\"><div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::SIMPLE_PAGE_PANEL.default_classes());
        sink.buf.push_static("\"");
        if self.wide {
            sink.buf.push_static(" data-kxed-width=\"wide\"");
        }
        sink.buf.push_static(">");
        if let Some(r) = render_ctx {
            r.render_hook_to(PageHook::SimplePageStart, HookPayload::Page, sink);
        }
        if let Some(brand) = &self.brand {
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::SIMPLE_PAGE_BRAND.default_classes());
            sink.buf.push_static("\">");
            brand.render(ctx, sink);
            sink.buf.push_static("</div>");
        }
        if let Some(heading) = &self.heading {
            sink.buf.push_static("<h1 class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::SIMPLE_PAGE_HEADING.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(&heading.get(ctx));
            sink.buf.push_static("</h1>");
        }
        if let Some(subheading) = &self.subheading {
            sink.buf.push_static("<p class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::SIMPLE_PAGE_SUBHEADING.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(&subheading.get(ctx));
            sink.buf.push_static("</p>");
        }
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::SIMPLE_PAGE_BODY.default_classes());
        sink.buf.push_static("\">");
        self.schema.get(ctx).render(ctx, sink);
        for child in &self.children {
            child.render(ctx, sink);
        }
        sink.buf.push_static("</div>");
        if let Some(footer) = &self.footer {
            sink.buf.push_static("<div class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::SIMPLE_PAGE_FOOTER.default_classes());
            sink.buf.push_static("\">");
            footer.get(ctx).render(ctx, sink);
            sink.buf.push_static("</div>");
        }
        if let Some(r) = render_ctx {
            r.render_hook_to(PageHook::SimplePageEnd, HookPayload::Page, sink);
        }
        sink.buf.push_static("</div></main>");
    }
}
