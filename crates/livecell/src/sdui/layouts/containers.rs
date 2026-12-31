//! 无状态容器：`Fieldset` 给一组字段加语义边框与 legend，`Grid` 声明栅格列数。两者都只写 `--kxed-cols*` 与 `--kxed-span*` 变量，断点规则在 layout.css 里。

use super::builders::{
    layout_children_builders, layout_condition_builders, layout_visibility_builders,
};
use super::span::{
    GridColumns, effective_condition, render_children, span_declarations, style_attribute,
};
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, ElementKind, IntoClosure, IntoSchema, Schema,
    SchemaComponent, SchemaNode, SchemaSource, Surface, field_api::component_asset_builders,
    nested::collecting_hidden, shape,
};
use crate::sdui::{Assets, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_assets};

pub struct Fieldset {
    legend: Closure<String>,
    compact: Closure<bool>,
    required: Closure<bool>,
    surface: Closure<Surface>,
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    visible: Closure<bool>,
    visible_when: Option<Condition>,
    columns: GridColumns,
    span: ColumnSpan,
    assets: Assets,
}

impl Fieldset {
    pub fn make(legend: impl IntoClosure<String>) -> Self {
        Self {
            legend: legend.into_closure(),
            compact: Closure::value(false),
            required: Closure::value(false),
            surface: Closure::value(Surface::default()),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            visible: Closure::value(true),
            visible_when: None,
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

    /// 在 legend 上打必填标记，读屏随组名读出「必填」。只是标记，校验仍由组内字段各自声明。
    pub fn required(self) -> Self {
        self.required_if(true)
    }

    pub fn required_if(mut self, required: impl IntoClosure<bool>) -> Self {
        self.required = required.into_closure();
        self
    }

    /// 容器外观，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器里是无边框分组。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    layout_children_builders!();
    layout_visibility_builders!();
    layout_condition_builders!();

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let cond = effective_condition(ctx, self.visible_when.as_ref());
        let child_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                render_children(&self.schema, &self.children, &child_ctx, sink);
            }
            return;
        }
        let surface = self.surface.get(&child_ctx);
        let compact = self.compact.get(&child_ctx);
        let (block, look) = (shape::Block::Fieldset, (surface, compact));
        let _shape = shape::open_as(&child_ctx, block, look, &self.columns, &self.span);
        let mut attrs = AttrBag::new()
            .class(ElementKind::FIELDSET.default_classes())
            .data(Surface::DATA, surface.name());
        if compact {
            attrs = attrs.class(ElementKind::FIELDSET_COMPACT.default_classes());
        }
        let mut declarations = span_declarations(&self.span, &child_ctx);
        if let Some(condition) = &self.visible_when {
            attrs = condition.toggle(attrs.attr("x-data", "{}"), ctx);
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let mut body_attrs = AttrBag::new().class(ElementKind::FIELDSET_BODY.default_classes());
        if let Some(style) = style_attribute(self.columns.declarations(&child_ctx)) {
            body_attrs = body_attrs
                .class(ElementKind::GRID.default_classes())
                .attr("style", style);
        }
        let legend = self.legend.get(&child_ctx);
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            render_children(&self.schema, &self.children, &child_ctx, s);
        });
        let required = self
            .required
            .get(&child_ctx)
            .then(|| ctx.sdui("sdui-required-hint"));
        let mark_class = ElementKind::REQUIRED.default_classes();
        crate::view! {
            <fieldset ..attrs>
                @if !legend.is_empty() {
                    <legend>
                        @if required.is_some() {
                            <span class={mark_class} aria-hidden="true">"* "</span>
                        }
                        {legend}
                        @if let Some(hint) = &required {
                            <span class="kxed-sr-only">" "{hint.as_str()}</span>
                        }
                    </legend>
                }
                <div ..body_attrs>{body}</div>
            </fieldset>
        }
        .render_to(sink);
        push_assets(sink, &self.assets);
    }
}

pub struct Grid {
    columns: GridColumns,
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    visible: Closure<bool>,
    visible_when: Option<Condition>,
    span: ColumnSpan,
    sidebar: Option<(u16, SchemaNode)>,
    assets: Assets,
}

impl Grid {
    /// 基础档列数。窄屏与宽屏另有取值时再链 `columns_sm`、`columns_md` 与 `columns_lg`。
    pub fn make(columns: impl IntoClosure<u8>) -> Self {
        let mut grid = Self {
            columns: GridColumns::default(),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            visible: Closure::value(true),
            visible_when: None,
            span: ColumnSpan::default(),
            sidebar: None,
            assets: Assets::default(),
        };
        grid.columns.base = Some(columns.into_closure());
        grid
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    crate::sdui::layouts::layout_columns_builders!(columns);

    layout_children_builders!();
    layout_visibility_builders!();
    layout_condition_builders!();

    /// 右侧加一列固定像素宽的侧栏，放预览、摘要一类内容；栅格的列数与子项归主列。主列放不下 20rem 时侧栏整列落到下面居中。
    pub fn sidebar(mut self, width: u16, sidebar: impl SchemaComponent) -> Self {
        self.sidebar = Some((width, SchemaNode::component(sidebar)));
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let cond = effective_condition(ctx, self.visible_when.as_ref());
        let child_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                render_children(&self.schema, &self.children, &child_ctx, sink);
                if let Some((_, sidebar)) = &self.sidebar {
                    sidebar.render(&child_ctx, sink);
                }
            }
            return;
        }
        let _shape = shape::open(&child_ctx, shape::Block::Grid, &self.columns, &self.span);
        // 有侧栏时列数仍声明在根上，主列里的栅格继承它。
        let mut declarations = self.columns.declarations(&child_ctx);
        let class = match &self.sidebar {
            Some((width, _)) => {
                declarations.push(format!("--kxed-aside-width:{width}px"));
                "kxed-grid-sidebar"
            }
            None => ElementKind::GRID.default_classes(),
        };
        declarations.extend(span_declarations(&self.span, &child_ctx));
        let mut attrs = AttrBag::new().class(class);
        if let Some(condition) = &self.visible_when {
            attrs = condition.toggle(attrs.attr("x-data", "{}"), ctx);
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let fields = |s: &mut RenderSink<'_>| {
            render_children(&self.schema, &self.children, &child_ctx, s);
        };
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            let Some((_, sidebar)) = &self.sidebar else {
                return fields(s);
            };
            let content = Lazy::new(fields);
            let aside = Lazy::new(|s: &mut RenderSink<'_>| sidebar.render(&child_ctx, s));
            crate::view! {
                <div class="kxed-grid-main"><div class="kxed-grid">{content}</div></div>
            }
            .render_to(s);
            crate::view! {
                <div class="kxed-grid-aside">{aside}</div>
            }
            .render_to(s);
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
        push_assets(sink, &self.assets);
    }
}
