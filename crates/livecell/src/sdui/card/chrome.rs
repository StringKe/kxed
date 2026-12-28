//! `Card` 本体：标题、extra、封面、正文子 schema、底部操作、加载骨架、尺寸档、外观与 hoverable 修饰共用一套外壳。加载态直接复用 `Skeleton`，不重复实现骨架屏。

use super::{
    card_condition_builders, card_style, card_visibility_builders, effective_condition,
    render_children, style_attribute,
};
use crate::sdui::layouts::GridColumns;
use crate::sdui::schema::nested::{collecting, collecting_hidden};
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, ElementKind, IntoClosure, IntoSchema, Schema,
    SchemaComponent, SchemaNode, SchemaSource, Size, Surface, field_api::component_asset_builders,
    shape,
};
use crate::sdui::{
    Assets, AttrBag, AttrBagExt, HtmlBuffer, Lazy, PreEscaped, RenderSink, RenderSsr, push_assets,
    push_style,
};

const CARD: ElementKind = ElementKind::new("kxed-card");
const CARD_HOVERABLE: ElementKind = ElementKind::new("kxed-card-hoverable");
const CARD_COVER: ElementKind = ElementKind::new("kxed-card-cover");
const CARD_HEADER: ElementKind = ElementKind::new("kxed-card-header");
const CARD_TITLE: ElementKind = ElementKind::new("kxed-card-title");
const CARD_EXTRA: ElementKind = ElementKind::new("kxed-card-extra");
const CARD_BODY: ElementKind = ElementKind::new("kxed-card-body");
const CARD_FOOTER: ElementKind = ElementKind::new("kxed-card-footer");

pub struct Card {
    title: Option<Closure<String>>,
    extra: Option<Closure<PreEscaped<String>>>,
    cover: Option<Closure<PreEscaped<String>>>,
    schema: SchemaSource,
    children: Vec<SchemaNode>,
    footer: Option<SchemaSource>,
    loading: Closure<bool>,
    size: Closure<Size>,
    surface: Closure<Surface>,
    hoverable: bool,
    href: Option<Closure<String>>,
    visible: Closure<bool>,
    visible_when: Option<Condition>,
    columns: GridColumns,
    span: ColumnSpan,
    assets: Assets,
}

impl Default for Card {
    fn default() -> Self {
        Self::make()
    }
}

impl Card {
    pub fn make() -> Self {
        Self {
            title: None,
            extra: None,
            cover: None,
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            footer: None,
            loading: Closure::value(false),
            size: Closure::value(Size::Md),
            surface: Closure::value(Surface::default()),
            hoverable: false,
            href: None,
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
    card_visibility_builders!();
    card_condition_builders!();

    closure_builders! {
        title(title: String) => Some;
        /// 标题行末端的操作区，例如「查看全部」链接或一个下拉菜单按钮。
        extra(extra: PreEscaped<String>) => Some;
        /// 封面图或任意置顶内容，贴满卡片顶部、不带内边距。
        cover(cover: PreEscaped<String>) => Some;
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

    /// 底部操作区，与正文之间用分隔线隔开。
    pub fn footer(mut self, schema: impl IntoSchema) -> Self {
        self.footer = Some(schema.into_schema());
        self
    }

    closure_builders! {
        /// 加载中时正文换成骨架屏，标题、封面与 extra 不受影响。
        loading(loading: bool);
        /// 头部高度、标题字号与内边距的档位；正文、底部与分区里的控件不跟着变档。
        size(size: Size);
        /// 容器外观，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器里是无边框分组。
        surface(surface: Surface);
        /// 整张卡片作为链接，外层标签改为 `<a href>`，href 经 `is_safe_href` 校验，被拒时退回普通卡片。
        /// HTML 不允许 `<a>` 嵌套 `<a>` 或 `<button>`：设了 href 的卡片，`extra`、正文与 `footer` 里不要放链接、按钮等可交互控件。
        href(href: String) => Some;
    }

    /// 悬停时抬升阴影，提示卡片可交互。
    pub fn hoverable(mut self) -> Self {
        self.hoverable = true;
        self
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let cond = effective_condition(ctx, self.visible_when.as_ref());
        let child_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                render_children(&self.schema, &self.children, &child_ctx, sink);
                if let Some(footer) = &self.footer {
                    footer.get(&child_ctx).render(&child_ctx, sink);
                }
            }
            return;
        }
        let surface = self.surface.get(&child_ctx);
        let title = self
            .title
            .as_ref()
            .map(|t| t.get(&child_ctx))
            .filter(|t| !t.is_empty());
        let extra = self
            .extra
            .as_ref()
            .map(|e| e.get(&child_ctx))
            .filter(|e| !e.0.is_empty());
        let has_header = title.is_some() || extra.is_some();
        let block = shape::Block::section(has_header, false, false);
        let _shape = shape::open_as(
            &child_ctx,
            block,
            (surface, false),
            &self.columns,
            &self.span,
        );
        let mut attrs = AttrBag::new()
            .class(CARD.default_classes())
            .data(Size::DATA, self.size.get(&child_ctx).regular().name())
            .data(Surface::DATA, surface.name());
        if self.hoverable {
            attrs = attrs.class(CARD_HOVERABLE.default_classes());
        }
        let mut declarations: Vec<String> = self.span.style(&child_ctx).into_iter().collect();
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
        let content = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(cover) = &self.cover {
                let html = cover.get(&child_ctx);
                if !html.0.is_empty() {
                    crate::view! {
                        <div class={CARD_COVER.default_classes()}>{html}</div>
                    }
                    .render_to(s);
                }
            }
            if has_header {
                self.render_header(title.as_deref(), extra.as_ref(), s);
            }
            self.render_body(&child_ctx, s);
            self.render_footer(&child_ctx, s);
        });
        let href = self
            .href
            .as_ref()
            .map(|href| href.get(&child_ctx))
            .filter(|href| !href.is_empty() && crate::url::is_safe_href(href));
        if let Some(href) = href {
            crate::view! {
                <a ..attrs href={href.as_str()}>{content}</a>
            }
            .render_to(sink);
        } else {
            crate::view! {
                <div ..attrs>{content}</div>
            }
            .render_to(sink);
        }
        push_style(sink, card_style());
        push_assets(sink, &self.assets);
    }

    fn render_header(
        &self,
        title: Option<&str>,
        extra: Option<&PreEscaped<String>>,
        sink: &mut RenderSink<'_>,
    ) {
        crate::view! {
            <div class={CARD_HEADER.default_classes()}>
                @if let Some(title) = title {
                    <h2 class={CARD_TITLE.default_classes()} title={title}>{title}</h2>
                }
                @if let Some(extra) = extra {
                    <div class={CARD_EXTRA.default_classes()}>{PreEscaped(extra.0.as_str())}</div>
                }
            </div>
        }
        .render_to(sink);
    }

    fn render_body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let loading = self.loading.get(ctx);
        let mut attrs = AttrBag::new().class(CARD_BODY.default_classes());
        if loading {
            attrs = attrs.aria("busy", "true");
        }
        if let Some(style) = style_attribute(self.columns.declarations(ctx)) {
            attrs = attrs
                .class(ElementKind::GRID.default_classes())
                .attr("style", style);
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            if loading {
                s.render(crate::sdui::Skeleton::make().rows(3));
            } else {
                render_children(&self.schema, &self.children, ctx, s);
            }
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
    }

    fn render_footer(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(footer) = &self.footer else {
            return;
        };
        if collecting(ctx) {
            footer.get(ctx).render(ctx, sink);
            return;
        }
        let mut buf = HtmlBuffer::new();
        let mut inner = RenderSink::new(&mut buf, sink.assets);
        footer.get(ctx).render(ctx, &mut inner);
        let html = buf.into_string();
        if !html.is_empty() {
            crate::view! {
                <div class={CARD_FOOTER.default_classes()}>{PreEscaped(html.as_str())}</div>
            }
            .render_to(sink);
        }
    }
}

crate::sdui::schema::impl_schema_render!(Card);
