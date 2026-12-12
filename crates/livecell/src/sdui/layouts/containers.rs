//! 无状态容器：`Fieldset` 给一组字段加语义边框与 legend，`Grid` 声明栅格列数。两者都只写 `--kxed-cols*` 与 `--kxed-span*` 变量，断点规则在 layout.css 里。

use super::span::{layouts_style, span_declarations, style_attribute, GridColumns};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure,
    IntoSchema, Schema, SchemaComponent, SchemaNode, SchemaSource, Surface,
};
use crate::sdui::{
    push_assets, push_style, Assets, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr,
};

pub struct Fieldset {
    legend: Closure<String>,
    compact: Closure<bool>,
    surface: Closure<Surface>,
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    columns: GridColumns,
    span: ColumnSpan,
    assets: Assets,
}

impl Fieldset {
    pub fn make(legend: impl IntoClosure<String>) -> Self {
        Self {
            legend: legend.into_closure(),
            compact: Closure::value(false),
            surface: Closure::value(Surface::default()),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            columns: GridColumns::default(),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    crate::sdui::layouts::layout_columns_builders!(columns);

    /// 收紧内边距与行距，与 `Section::compact` 同一档。
    pub fn compact(self) -> Self {
        self.compact_if(true)
    }

    pub fn compact_if(mut self, compact: impl IntoClosure<bool>) -> Self {
        self.compact = compact.into_closure();
        self
    }

    /// 容器外观，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器里是无边框分组。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    pub fn child(mut self, child: impl SchemaComponent) -> Self {
        self.children.push(SchemaNode::component(child));
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.children.extend(children);
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new()
            .class(ElementKind::FIELDSET.default_classes())
            .data(Surface::DATA, self.surface.get(ctx).name());
        let compact = self.compact.get(ctx);
        if compact {
            attrs = attrs.class(ElementKind::FIELDSET_COMPACT.default_classes());
        }
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            attrs = attrs.attr("style", style);
        }
        let mut body_attrs = AttrBag::new().class(ElementKind::FIELDSET_BODY.default_classes());
        if let Some(style) = style_attribute(self.columns.declarations(ctx)) {
            body_attrs = body_attrs
                .class(ElementKind::GRID.default_classes())
                .attr("style", style);
        }
        let legend = self.legend.get(ctx);
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.schema.get(ctx).render(ctx, s);
            for child in &self.children {
                child.render(ctx, s);
            }
        });
        crate::view! {
            <fieldset ..attrs>
                <legend>{legend}</legend>
                <div ..body_attrs>{body}</div>
            </fieldset>
        }
        .render_to(sink);
        if compact {
            push_style(sink, layouts_style());
        }
        push_assets(sink, &self.assets);
    }
}

pub struct Grid {
    columns: GridColumns,
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    span: ColumnSpan,
    assets: Assets,
}

impl Grid {
    /// 基础档列数。窄屏与宽屏另有取值时再链 `columns_sm`、`columns_md` 与 `columns_lg`。
    pub fn make(columns: impl IntoClosure<u8>) -> Self {
        let mut grid = Self {
            columns: GridColumns::default(),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        };
        grid.columns.base = Some(columns.into_closure());
        grid
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    crate::sdui::layouts::layout_columns_builders!(columns);

    pub fn child(mut self, child: impl SchemaComponent) -> Self {
        self.children.push(SchemaNode::component(child));
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.children.extend(children);
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut declarations = self.columns.declarations(ctx);
        declarations.extend(span_declarations(&self.span, ctx));
        let mut attrs = AttrBag::new().class(ElementKind::GRID.default_classes());
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.schema.get(ctx).render(ctx, s);
            for child in &self.children {
                child.render(ctx, s);
            }
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
        push_assets(sink, &self.assets);
    }
}
