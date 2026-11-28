//! `Card` 本体：标题、extra、封面、正文子 schema、底部操作、加载骨架、尺寸档、外观与 hoverable 修饰共用一套外壳。加载态直接复用 `Skeleton`，不重复实现骨架屏。

use super::card_style;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, IntoSchema, Schema, SchemaComponent,
    SchemaSource, Size, Surface,
};
use crate::sdui::{Html, HtmlDiv, HtmlH2, ToHtml};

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
    extra: Option<Closure<Html>>,
    cover: Option<Closure<Html>>,
    schema: SchemaSource,
    children: Vec<Html>,
    footer: Option<SchemaSource>,
    loading: Closure<bool>,
    size: Closure<Size>,
    surface: Closure<Surface>,
    hoverable: bool,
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
        }
    }

    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = Some(title.into_closure());
        self
    }

    /// 标题行末端的操作区，例如「查看全部」链接或一个下拉菜单按钮。
    pub fn extra(mut self, extra: impl IntoClosure<Html>) -> Self {
        self.extra = Some(extra.into_closure());
        self
    }

    /// 封面图或任意置顶内容，贴满卡片顶部、不带内边距。
    pub fn cover(mut self, cover: impl IntoClosure<Html>) -> Self {
        self.cover = Some(cover.into_closure());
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

    /// 悬停时抬升阴影，提示卡片可交互。
    pub fn hoverable(mut self) -> Self {
        self.hoverable = true;
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut root = HtmlDiv::new().class(CARD.default_classes());
        if let Some(size) = self.size.get(ctx).data_value() {
            root = root.data(Size::DATA, size);
        }
        root = root.data(Surface::DATA, self.surface.get(ctx).name());
        if self.hoverable {
            root = root.class(CARD_HOVERABLE.default_classes());
        }
        if let Some(cover) = &self.cover {
            root = root.child(
                HtmlDiv::new()
                    .class(CARD_COVER.default_classes())
                    .child(cover.get(ctx)),
            );
        }
        if self.title.is_some() || self.extra.is_some() {
            root = root.child(self.header(ctx));
        }
        root = root.child(self.body(ctx));
        if let Some(footer) = &self.footer {
            root = root.child(
                HtmlDiv::new()
                    .class(CARD_FOOTER.default_classes())
                    .child(footer.get(ctx).render(ctx)),
            );
        }
        root.to_html().style(card_style())
    }

    fn header(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut header = HtmlDiv::new().class(CARD_HEADER.default_classes());
        if let Some(title) = &self.title {
            let title = title.get(ctx);
            header = header.child(
                HtmlH2::new()
                    .class(CARD_TITLE.default_classes())
                    .title(&title)
                    .child(Html::text(&title)),
            );
        }
        if let Some(extra) = &self.extra {
            header = header.child(
                HtmlDiv::new()
                    .class(CARD_EXTRA.default_classes())
                    .child(extra.get(ctx)),
            );
        }
        header.to_html()
    }

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut body = HtmlDiv::new().class(CARD_BODY.default_classes());
        if self.loading.get(ctx) {
            body = body
                .aria("busy", "true")
                .child(crate::sdui::Skeleton::make().rows(3).render());
        } else {
            body = body
                .child(self.schema.get(ctx).render(ctx))
                .children(self.children.clone());
        }
        body.to_html()
    }
}

impl SchemaComponent for Card {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}
