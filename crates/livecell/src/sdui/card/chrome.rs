//! `Card` 本体：标题、extra、封面、正文子 schema、底部操作、加载骨架、尺寸档、外观与 hoverable 修饰共用一套外壳。加载态直接复用 `Skeleton`，不重复实现骨架屏。

use super::card_style;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaNode,
    SchemaSource, Size, Surface,
};
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr};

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
            size: Closure::value(Size::Sm),
            surface: Closure::value(Surface::default()),
            hoverable: false,
            href: None,
        }
    }

    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = Some(title.into_closure());
        self
    }

    /// 标题行末端的操作区，例如「查看全部」链接或一个下拉菜单按钮。
    pub fn extra(mut self, extra: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.extra = Some(extra.into_closure());
        self
    }

    /// 封面图或任意置顶内容，贴满卡片顶部、不带内边距。
    pub fn cover(mut self, cover: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.cover = Some(cover.into_closure());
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

    /// 底部操作区，与正文之间用分隔线隔开。
    pub fn footer(mut self, schema: impl IntoSchema) -> Self {
        self.footer = Some(schema.into_schema());
        self
    }

    /// 加载中时正文换成骨架屏，标题、封面与 extra 不受影响。
    pub fn loading(mut self, loading: impl IntoClosure<bool>) -> Self {
        self.loading = loading.into_closure();
        self
    }

    /// 头部高度、标题字号与内边距的档位，xs 与 sm 同档；正文、底部与分区里的控件不跟着变档。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 容器外观，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器里是无边框分组。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    /// 整张卡片作为链接，外层标签改为 `<a href>`，href 经 `is_safe_href` 校验，被拒时退回普通卡片。
    /// HTML 不允许 `<a>` 嵌套 `<a>` 或 `<button>`：设了 href 的卡片，`extra`、正文与 `footer` 里不要放链接、按钮等可交互控件。
    pub fn href(mut self, href: impl IntoClosure<String>) -> Self {
        self.href = Some(href.into_closure());
        self
    }

    /// 悬停时抬升阴影，提示卡片可交互。
    pub fn hoverable(mut self) -> Self {
        self.hoverable = true;
        self
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new().class(CARD.default_classes());
        if let Some(size) = self.size.get(ctx).data_value() {
            attrs = attrs.data(Size::DATA, size);
        }
        attrs = attrs.data(Surface::DATA, self.surface.get(ctx).name());
        if self.hoverable {
            attrs = attrs.class(CARD_HOVERABLE.default_classes());
        }
        let content = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(cover) = &self.cover {
                let html = cover.get(ctx);
                crate::view! {
                    <div class={CARD_COVER.default_classes()}>{html}</div>
                }
                .render_to(s);
            }
            if self.title.is_some() || self.extra.is_some() {
                self.render_header(ctx, s);
            }
            self.render_body(ctx, s);
            if let Some(footer) = &self.footer {
                let footer_body = Lazy::new(|s2: &mut RenderSink<'_>| {
                    footer.get(ctx).render(ctx, s2);
                });
                crate::view! {
                    <div class={CARD_FOOTER.default_classes()}>{footer_body}</div>
                }
                .render_to(s);
            }
        });
        let href = self
            .href
            .as_ref()
            .map(|href| href.get(ctx))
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
    }

    fn render_header(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let title = self.title.as_ref().map(|t| t.get(ctx));
        let extra = self.extra.as_ref().map(|e| e.get(ctx));
        crate::view! {
            <div class={CARD_HEADER.default_classes()}>
                @if let Some(ref title) = title {
                    <h2 class={CARD_TITLE.default_classes()} title={title.as_str()}>{title}</h2>
                }
                @if let Some(ref extra) = extra {
                    <div class={CARD_EXTRA.default_classes()}>{PreEscaped(extra.0.as_str())}</div>
                }
            </div>
        }
        .render_to(sink);
    }

    fn render_body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let loading = self.loading.get(ctx);
        let aria_busy = loading.then_some("true");
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            if loading {
                s.render(crate::sdui::Skeleton::make().rows(3));
            } else {
                self.schema.get(ctx).render(ctx, s);
                for child in &self.children {
                    child.render(ctx, s);
                }
            }
        });
        crate::view! {
            <div class={CARD_BODY.default_classes()} aria-busy=aria_busy>{body}</div>
        }
        .render_to(sink);
    }
}

crate::sdui::schema::impl_schema_render!(Card);
