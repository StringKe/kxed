//! Section：分节容器，可紧凑、可选外观、可折叠。折叠态放在 Alpine 的 `x-data` 里会被每一次服务端 morph 重新初始化，因此用 `<details>` 拿原生开合，再用 `$set` 把结果暂存进 field store；暂存值随下一次批次与重挂回到服务端，渲染出的 `open` 与浏览器一致。

use super::builders::{layout_children_builders, layout_visibility_builders};
use super::span::{
    GridColumns, layouts_style, render_children, span_declarations, state_segment, style_attribute,
};
use crate::sdui::overlay::help_mark;
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, ElementKind, IntoClosure, IntoSchema, Schema,
    SchemaComponent, SchemaNode, SchemaSource, Surface, field_api::component_asset_builders,
    nested::collecting_hidden, shape,
};
use crate::sdui::{
    Assets, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_assets, push_style,
};

/// 分节折叠态在 field store 里的顶层命名空间。展开态是可回退的 UI 状态而不是字段值，独占一个顶层键才不会与产品字段撞名，也不会被字段的 dehydrate 带进提交面。
pub const SECTION_FIELD_ROOT: &str = "$section";

pub struct Section {
    key: Option<Closure<String>>,
    heading: Closure<String>,
    show_heading: bool,
    description: Option<Closure<String>>,
    description_inline: bool,
    collapsed: Closure<bool>,
    collapsible: Closure<bool>,
    compact: Closure<bool>,
    surface: Closure<Surface>,
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    heading_suffix: Vec<SchemaNode>,
    body_visible_when: Option<Condition>,
    visible: Closure<bool>,
    columns: GridColumns,
    span: ColumnSpan,
    assets: Assets,
}

impl Section {
    pub fn make(heading: impl IntoClosure<String>) -> Self {
        Self {
            key: None,
            heading: heading.into_closure(),
            show_heading: true,
            description: None,
            description_inline: false,
            collapsed: Closure::value(false),
            collapsible: Closure::value(false),
            compact: Closure::value(false),
            surface: Closure::value(Surface::default()),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            heading_suffix: Vec::new(),
            body_visible_when: None,
            visible: Closure::value(true),
            columns: GridColumns::default(),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    crate::sdui::layouts::layout_columns_builders!(columns);

    /// 折叠态在 store 里的键。缺省时由标题规整而来，同页出现同名标题时用它区分开。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    /// 说明默认收进标题后的问号，悬停或聚焦时显示；没有标题或可折叠的分节仍把说明写在标题下。
    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 说明照常写在标题下，例如概览卡片里需要一直看得见的补充。
    pub fn description_inline(mut self) -> Self {
        self.description_inline = true;
        self
    }

    /// 不渲染 `<h2>`，用于页签内容区里与页签同名的分节。`description` 为空时整个 header 一并省掉；
    /// 折叠态的 `<summary>` 是点击目标，必须有标题，因此 `collapsible` 或 `collapsed` 时本设置被忽略。
    /// 折叠状态键仍按标题生成。
    pub fn without_heading(mut self) -> Self {
        self.show_heading = false;
        self
    }

    /// 标题后面的控件，例如启用开关，排在标题与问号之后。控件与正文字段一样进绑定、校验与提交面，可多次调用。
    /// 折叠分节的标题是 `<summary>`，里面不能放可交互控件，此时控件改排在正文最前面。
    pub fn heading_suffix(mut self, component: impl SchemaComponent) -> Self {
        self.heading_suffix.push(SchemaNode::component(component));
        self
    }

    /// 正文按同页字段值在浏览器里当帧显隐，条件为假时只剩标题。路径规则同字段的 `visible_when`。
    /// 这里只收起显示：正文字段的校验与提交面仍由各字段自己的 `visible_when` 与 `saved` 决定。
    pub fn body_visible_when(mut self, condition: Condition) -> Self {
        self.body_visible_when = Some(condition);
        self
    }

    /// 收紧内边距与行距，供密集排布的次级分节使用。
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

    pub fn collapsible(self) -> Self {
        self.collapsible_if(true)
    }

    pub fn collapsible_if(mut self, collapsible: impl IntoClosure<bool>) -> Self {
        self.collapsible = collapsible.into_closure();
        self
    }

    /// 初始折叠。store 里已有该分节的展开态时以 store 为准，这里只是首次渲染的默认值。
    pub fn collapsed(self) -> Self {
        self.collapsed_if(true)
    }

    pub fn collapsed_if(mut self, collapsed: impl IntoClosure<bool>) -> Self {
        self.collapsed = collapsed.into_closure();
        self.collapsible = Closure::value(true);
        self
    }

    layout_children_builders!();
    layout_visibility_builders!();

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                self.render_heading_suffix(ctx, sink);
                render_children(&self.schema, &self.children, ctx, sink);
            }
            return;
        }
        let collapsed = self.collapsed.get(ctx);
        let collapsible = self.collapsible.get(ctx) || collapsed;
        let style = style_attribute(span_declarations(&self.span, ctx));
        let modifiers = self.modifiers(ctx, collapsible);
        let block = shape::Block::section(self.show_heading, collapsible, collapsed);
        let _shape = shape::open(ctx, block, &self.columns, &self.span);
        let ctx = &ctx.shaped_if(!collapsed);
        if collapsible {
            self.render_disclosure(ctx, &modifiers, style, collapsed, sink);
        } else {
            self.render_static_shell(ctx, &modifiers, style, sink);
        }
        // 只有形态修饰真的用上时才带样式表，普通分节的资产集合因此不变。
        if !modifiers.is_empty() {
            push_style(sink, layouts_style());
        }
        push_assets(sink, &self.assets);
    }

    fn modifiers(&self, ctx: &ClosureCtx<'_>, collapsible: bool) -> Vec<&'static str> {
        let mut classes = Vec::new();
        if self.compact.get(ctx) {
            classes.push(ElementKind::SECTION_COMPACT.default_classes());
        }
        if collapsible {
            classes.push(ElementKind::SECTION_COLLAPSIBLE.default_classes());
        }
        classes
    }

    fn state_key(&self, ctx: &ClosureCtx<'_>) -> String {
        let raw = match &self.key {
            Some(key) => key.get(ctx),
            None => self.heading.get(ctx),
        };
        state_segment(&raw, "section")
    }

    fn shell_attrs(
        &self,
        ctx: &ClosureCtx<'_>,
        modifiers: &[&'static str],
        style: Option<String>,
    ) -> AttrBag {
        let mut attrs = AttrBag::new()
            .class(ElementKind::SECTION.default_classes())
            .data(Surface::DATA, self.surface.get(ctx).name());
        for class in modifiers {
            attrs = attrs.class(*class);
        }
        if let Some(style) = style {
            attrs = attrs.attr("style", style);
        }
        attrs
    }

    fn render_heading_suffix(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let ctx = &ctx.shaped_if(false);
        (self.heading_suffix.iter()).for_each(|node| node.render(ctx, sink));
    }

    /// `leading_suffix` 为真时标题后的控件排在正文最前面，折叠分节用它。
    fn render_body(&self, ctx: &ClosureCtx<'_>, leading_suffix: bool, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new().class(ElementKind::SECTION_BODY.default_classes());
        let mut declarations = self.columns.declarations(ctx);
        if !declarations.is_empty() {
            attrs = attrs.class(ElementKind::GRID.default_classes());
        }
        if let Some(condition) = &self.body_visible_when {
            attrs = attrs
                .attr("x-data", "{}")
                .attr("x-show", condition.expression(ctx));
            // 首屏按服务端求值结果隐藏，Alpine 接管前不闪一下正文。
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            if leading_suffix {
                self.render_heading_suffix(ctx, s);
            }
            render_children(&self.schema, &self.children, ctx, s);
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
    }

    fn render_static_shell(
        &self,
        ctx: &ClosureCtx<'_>,
        modifiers: &[&'static str],
        style: Option<String>,
        sink: &mut RenderSink<'_>,
    ) {
        let attrs = self.shell_attrs(ctx, modifiers, style);
        let heading = self.show_heading.then(|| self.heading.get(ctx));
        let mut description = self.description.as_ref().map(|d| d.get(ctx));
        let has_suffix = !self.heading_suffix.is_empty();
        let has_header = heading.is_some() || description.is_some() || has_suffix;
        let mark = if heading.is_some() && !self.description_inline {
            let key = format!("section-{}", self.state_key(ctx));
            description.take().map(|text| help_mark(text, key, ctx))
        } else {
            None
        };
        // 标题后面跟着问号或控件时，三者排成一行。
        let has_title_row = mark.is_some() || has_suffix;
        let body = Lazy::new(|s: &mut RenderSink<'_>| self.render_body(ctx, false, s));
        let title = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(mark) = &mark {
                mark.render_schema(ctx, s);
            }
        });
        let suffix = Lazy::new(|s: &mut RenderSink<'_>| self.render_heading_suffix(ctx, s));
        crate::view! {
            <section ..attrs>
                @if has_header {
                    <div class={ElementKind::SECTION_HEADER.default_classes()}>
                        @if has_title_row {
                            <div class="kxed-section-title">
                                @if let Some(ref heading) = heading { <h2>{heading}</h2> }
                                {title}
                                @if has_suffix { <div class="kxed-section-suffix">{suffix}</div> }
                            </div>
                        } else {
                            @if let Some(ref heading) = heading { <h2>{heading}</h2> }
                        }
                        @if let Some(ref text) = description {
                            <p class={ElementKind::SECTION_DESCRIPTION.default_classes()}>{text}</p>
                        }
                    </div>
                }
                {body}
            </section>
        }
        .render_to(sink);
    }

    fn render_disclosure(
        &self,
        ctx: &ClosureCtx<'_>,
        modifiers: &[&'static str],
        style: Option<String>,
        collapsed: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let key = self.state_key(ctx);
        let path = format!("{SECTION_FIELD_ROOT}.{key}");
        let open = ctx
            .get(&path)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(!collapsed);
        let mut attrs = self
            .shell_attrs(ctx, modifiers, style)
            .data("livecell-key", format!("section:{key}"));
        if open {
            attrs = attrs.boolean("open", true);
        }
        attrs = attrs
            .attr("x-data", "{}")
            .attr("x-on:toggle", format!("$set('{path}', $el.open)"));
        let summary = Lazy::new(|s: &mut RenderSink<'_>| self.render_summary(ctx, s));
        let body = Lazy::new(|s: &mut RenderSink<'_>| self.render_body(ctx, true, s));
        crate::view! {
            <details ..attrs>
                {summary}
                {body}
            </details>
        }
        .render_to(sink);
    }

    /// `<summary>` 只收 phrasing content 与 heading content，说明因此用 `<span>` 而不是 `<p>`。
    fn render_summary(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let class = format!(
            "{} {}",
            ElementKind::SECTION_HEADER.default_classes(),
            ElementKind::SECTION_TOGGLE.default_classes()
        );
        let heading = self.heading.get(ctx);
        let description = self.description.as_ref().map(|d| d.get(ctx));
        crate::view! {
            <summary class={class.as_str()}>
                <h2>{heading}</h2>
                @if let Some(ref text) = description {
                    <span class={ElementKind::SECTION_DESCRIPTION.default_classes()}>{text}</span>
                }
            </summary>
        }
        .render_to(sink);
    }
}
