//! 无状态容器：`Fieldset` 给一组字段加语义边框与 legend，`Grid` 声明栅格列数。
//! 两者都只写 `--kxed-cols*` 与 `--kxed-span*` 变量，断点规则在 layout.css 里。

use super::span::{span_declarations, style_attribute, GridColumns};
use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure,
    IntoSchema, Schema, SchemaSource,
};
use crate::{Assets, Html, HtmlDiv, HtmlFieldset, HtmlLegend, ToHtml};

pub struct Fieldset {
    legend: Closure<String>,
    schema: SchemaSource,
    children: Vec<Html>,
    span: ColumnSpan,
    assets: Assets,
}

impl Fieldset {
    pub fn make(legend: impl IntoClosure<String>) -> Self {
        Self {
            legend: legend.into_closure(),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::layouts::layout_span_builders!(span);

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut fieldset = HtmlFieldset::new().class(ElementKind::FIELDSET.default_classes());
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            fieldset = fieldset.attr("style", style);
        }
        fieldset
            .child(HtmlLegend::new().child(Html::text(&self.legend.get(ctx))))
            .child(
                HtmlDiv::new()
                    .class(ElementKind::FIELDSET_BODY.default_classes())
                    .child(self.schema.get(ctx).render(ctx))
                    .children(self.children.clone()),
            )
            .to_html()
            .with_assets(&self.assets)
    }
}

pub struct Grid {
    columns: GridColumns,
    schema: SchemaSource,
    children: Vec<Html>,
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
    crate::layouts::layout_span_builders!(span);
    crate::layouts::layout_columns_builders!(columns);

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut declarations = self.columns.declarations(ctx);
        declarations.extend(span_declarations(&self.span, ctx));
        let mut grid = HtmlDiv::new().class(ElementKind::GRID.default_classes());
        if let Some(style) = style_attribute(declarations) {
            grid = grid.attr("style", style);
        }
        grid.child(self.schema.get(ctx).render(ctx))
            .children(self.children.clone())
            .to_html()
            .with_assets(&self.assets)
    }
}
