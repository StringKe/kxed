//! Group 与 Stack：照 Mantine 的同名组件，只负责把一组组件排成一行或一列，不带任何 chrome。
//! 默认值照 Mantine：间距 md，Group 换行、竖向居中、靠起始端，Stack 横向拉伸、靠顶端。只有偏离默认的取值写进 inline 变量，默认外观全由 CSS 给出。

use super::builders::{
    layout_children_builders, layout_condition_builders, layout_visibility_builders,
};
use super::span::{
    GridColumns, effective_condition, layouts_style, render_children, span_declarations,
    style_attribute,
};
use crate::sdui::schema::nested::collecting_hidden;
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, ElementKind, IntoClosure, IntoSchema, Schema,
    SchemaNode, SchemaSource, Size, field_api::component_asset_builders, shape,
};
use crate::sdui::widgets::css_length;
use crate::sdui::{
    Assets, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_assets, push_style,
};

/// 主轴上的排布，对应 CSS `justify-content`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexJustify {
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

impl FlexJustify {
    const fn css(self) -> &'static str {
        match self {
            Self::Start => "flex-start",
            Self::Center => "center",
            Self::End => "flex-end",
            Self::SpaceBetween => "space-between",
            Self::SpaceAround => "space-around",
            Self::SpaceEvenly => "space-evenly",
        }
    }
}

/// 交叉轴上的对齐，对应 CSS `align-items`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexAlign {
    Start,
    Center,
    End,
    Stretch,
    Baseline,
}

impl FlexAlign {
    const fn css(self) -> &'static str {
        match self {
            Self::Start => "flex-start",
            Self::Center => "center",
            Self::End => "flex-end",
            Self::Stretch => "stretch",
            Self::Baseline => "baseline",
        }
    }
}

/// Group 与 Stack 同形的字段与 builder。变量照 Mantine 的 `--group-*` / `--stack-*`，加 `kxed-` 前缀。
macro_rules! flex_layout {
    ($name:ident) => {
        impl $name {
            component_asset_builders!(assets);
            crate::sdui::layouts::layout_span_builders!(span);
            layout_children_builders!();
            layout_visibility_builders!();
            layout_condition_builders!();

            /// 子组件之间的间距，取 Mantine `theme.spacing` 的同名档，默认 md（16px）；紧凑档与输入档按同名常规档算。
            pub fn gap(mut self, gap: Size) -> Self {
                self.gap = Some(gap);
                self
            }

            pub fn justify(mut self, justify: FlexJustify) -> Self {
                self.justify = Some(justify);
                self
            }

            pub fn align(mut self, align: FlexAlign) -> Self {
                self.align = Some(align);
                self
            }

            fn declarations(&self, prefix: &str, ctx: &ClosureCtx<'_>) -> Vec<String> {
                let mut declarations = span_declarations(&self.span, ctx);
                if let Some(gap) = self.gap {
                    declarations.push(format!(
                        "--{prefix}-gap:var(--kxed-spacing-{})",
                        gap.regular().name()
                    ));
                }
                if let Some(justify) = self.justify {
                    declarations.push(format!("--{prefix}-justify:{}", justify.css()));
                }
                if let Some(align) = self.align {
                    declarations.push(format!("--{prefix}-align:{}", align.css()));
                }
                declarations
            }

            fn render_box(
                &self,
                kind: ElementKind,
                mut declarations: Vec<String>,
                grow: bool,
                title: Option<String>,
                ctx: &ClosureCtx<'_>,
                sink: &mut RenderSink<'_>,
            ) {
                let cond = effective_condition(ctx, self.visible_when.as_ref());
                let child_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
                if !self.visible.get(ctx) {
                    if collecting_hidden(ctx) {
                        render_children(&self.schema, &self.children, &child_ctx, sink);
                    }
                    return;
                }
                let _shape = shape::open(
                    &child_ctx,
                    shape::Block::Grid,
                    &GridColumns::default(),
                    &self.span,
                );
                let mut attrs = AttrBag::new().class(kind.default_classes());
                if let Some(condition) = &self.visible_when {
                    attrs = attrs
                        .attr("x-data", "{}")
                        .attr("x-show", condition.expression(ctx));
                    if !condition.matches_for_x_show(ctx) {
                        declarations.push("display:none".to_string());
                    }
                }
                if let Some(style) = style_attribute(declarations) {
                    attrs = attrs.attr("style", style);
                }
                if let Some(title) = title {
                    attrs = attrs.attr("title", title);
                }
                if grow {
                    attrs = attrs.data("grow", "");
                }
                let body = Lazy::new(|s: &mut RenderSink<'_>| {
                    render_children(&self.schema, &self.children, &child_ctx, s);
                });
                crate::view! {
                    <div ..attrs>{body}</div>
                }
                .render_to(sink);
                push_style(sink, layouts_style());
                push_assets(sink, &self.assets);
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::make()
            }
        }
    };
}

/// 横排一组组件，照 Mantine Group：默认换行、竖向居中、靠起始端、间距 md。
pub struct Group {
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    visible: Closure<bool>,
    visible_when: Option<Condition>,
    span: ColumnSpan,
    assets: Assets,
    gap: Option<Size>,
    justify: Option<FlexJustify>,
    align: Option<FlexAlign>,
    nowrap: bool,
    grow: bool,
    title: Option<Closure<String>>,
    max_width: Option<String>,
}

impl Group {
    pub fn make() -> Self {
        Self {
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            visible: Closure::value(true),
            visible_when: None,
            span: ColumnSpan::default(),
            assets: Assets::default(),
            gap: None,
            justify: None,
            align: None,
            nowrap: false,
            grow: false,
            title: None,
            max_width: None,
        }
    }

    /// 悬停说明，输出为外层 `<div>` 的 `title` 属性。
    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = Some(title.into_closure());
        self
    }

    /// 最大宽度，写成 CSS 长度（如 `24rem`），只放行数字加单位，其余取值被忽略。
    pub fn max_width(mut self, width: impl Into<String>) -> Self {
        let width = width.into();
        self.max_width = css_length(&width).map(str::to_owned);
        self
    }

    /// 不换行，放不下时子组件按 flex 规则收缩。
    pub fn nowrap(mut self) -> Self {
        self.nowrap = true;
        self
    }

    /// 子组件平分整行宽度。照 Mantine 的 `grow` 加默认开启的 `preventGrowOverflow`：每个子组件不超过等分宽，内容放不下时在自身内收缩，不挤占兄弟。
    pub fn grow(mut self) -> Self {
        self.grow = true;
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut declarations = self.declarations("kxed-group", ctx);
        if self.nowrap {
            declarations.push("--kxed-group-wrap:nowrap".to_string());
        }
        if let Some(width) = &self.max_width {
            declarations.push(format!("max-width:{width}"));
        }
        let title = self.title.as_ref().map(|title| title.get(ctx));
        self.render_box(
            ElementKind::GROUP,
            declarations,
            self.grow,
            title,
            ctx,
            sink,
        );
    }
}

flex_layout!(Group);

/// 竖排一组组件，照 Mantine Stack：子组件横向拉伸、靠顶端、间距 md。
pub struct Stack {
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    visible: Closure<bool>,
    visible_when: Option<Condition>,
    span: ColumnSpan,
    assets: Assets,
    gap: Option<Size>,
    justify: Option<FlexJustify>,
    align: Option<FlexAlign>,
}

impl Stack {
    pub fn make() -> Self {
        Self {
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            visible: Closure::value(true),
            visible_when: None,
            span: ColumnSpan::default(),
            assets: Assets::default(),
            gap: None,
            justify: None,
            align: None,
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let declarations = self.declarations("kxed-stack", ctx);
        self.render_box(ElementKind::STACK, declarations, false, None, ctx, sink);
    }
}

flex_layout!(Stack);
