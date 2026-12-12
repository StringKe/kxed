//! Skeleton：内容到达前按最终版式占位。占位块对读屏隐藏，外层以 `role="status"` 加 `aria-busy` 宣告「正在加载」；`loading(false)` 时直接渲染真实内容。

use super::{feedback_style, write_screen_reader_text};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaSource, Size};
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};

/// 段落最多行数。骨架只示意版式，行数再多也不会更像真实内容，反而拉长首屏。
const MAX_ROWS: u8 = 12;

/// 一个占位块。宽度是百分比，写进 `--kxed-skeleton-width` 前夹进 `1..=100`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkeletonBlock {
    /// 头像，`circle` 为假时是圆角方块。
    Avatar {
        circle: bool,
    },
    Title,
    Line {
        width: u8,
    },
    Button,
    Input,
    Image,
}

impl SkeletonBlock {
    fn render(self, sink: &mut RenderSink<'_>) {
        let (class, width) = match self {
            Self::Avatar { circle } => (
                if circle {
                    "kxed-skeleton-avatar kxed-skeleton-circle"
                } else {
                    "kxed-skeleton-avatar"
                },
                None,
            ),
            Self::Title => ("kxed-skeleton-title", None),
            Self::Line { width } => ("kxed-skeleton-line", Some(width.clamp(1, 100))),
            Self::Button => ("kxed-skeleton-button", None),
            Self::Input => ("kxed-skeleton-input", None),
            Self::Image => ("kxed-skeleton-image", None),
        };
        let full_class = format!("kxed-skeleton-block {class}");
        let style = width.map(|w| format!("--kxed-skeleton-width:{w}%"));
        crate::view! {
            <span class={full_class.as_str()} style=style></span>
        }
        .render_to(sink);
    }
}

pub struct Skeleton {
    avatar: Option<bool>,
    title: bool,
    rows: u8,
    blocks: Vec<SkeletonBlock>,
    active: bool,
    round: bool,
    size: Closure<Size>,
    label: Closure<String>,
    loading: Closure<bool>,
    content: Option<SchemaSource>,
}

impl Default for Skeleton {
    fn default() -> Self {
        Self::make()
    }
}

impl Skeleton {
    /// 标题加三行段落，最后一行较短。
    pub fn make() -> Self {
        Self {
            avatar: None,
            title: true,
            rows: 3,
            blocks: Vec::new(),
            active: false,
            round: false,
            size: Closure::value(Size::Md),
            label: crate::sdui::i18n::msg("sdui-loading"),
            loading: Closure::value(true),
            content: None,
        }
    }

    /// 只由给定占位块组成的骨架，例如一排按钮或一张图片。
    pub fn blocks(blocks: impl IntoIterator<Item = SkeletonBlock>) -> Self {
        Self {
            title: false,
            rows: 0,
            blocks: blocks.into_iter().collect(),
            ..Self::make()
        }
    }

    pub fn button() -> Self {
        Self::blocks([SkeletonBlock::Button])
    }

    pub fn input() -> Self {
        Self::blocks([SkeletonBlock::Input])
    }

    pub fn image() -> Self {
        Self::blocks([SkeletonBlock::Image])
    }

    pub fn avatar_only() -> Self {
        Self::blocks([SkeletonBlock::Avatar { circle: true }])
    }

    /// 段落左侧加圆形头像。
    pub fn with_avatar(mut self) -> Self {
        self.avatar = Some(true);
        self
    }

    pub fn with_square_avatar(mut self) -> Self {
        self.avatar = Some(false);
        self
    }

    pub fn without_title(mut self) -> Self {
        self.title = false;
        self
    }

    /// 段落行数，夹在 `0..=12`。
    pub fn rows(mut self, rows: u8) -> Self {
        self.rows = rows.min(MAX_ROWS);
        self
    }

    /// 占位块带扫光动画。系统开启「减少动态效果」时 CSS 关掉动画。
    pub fn active(mut self) -> Self {
        self.active = true;
        self
    }

    /// 占位块用 `--kxed-radius-pill` 全圆角。
    pub fn round(mut self) -> Self {
        self.round = true;
        self
    }

    /// 按钮与输入占位条的高度档位，取它替代的控件同一档；不设时跟随所在字段或工具条的档位。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 读屏播报的加载文案，默认 `Loading`。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    /// 是否仍在加载。为假时渲染 `content`，没有 content 时不渲染任何节点。
    pub fn loading(mut self, loading: impl IntoClosure<bool>) -> Self {
        self.loading = loading.into_closure();
        self
    }

    pub fn content(mut self, schema: impl IntoSchema) -> Self {
        self.content = Some(schema.into_schema());
        self
    }

    fn render_paragraph(&self, sink: &mut RenderSink<'_>) {
        if !self.title && self.rows == 0 {
            return;
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            if self.title {
                SkeletonBlock::Title.render(s);
            }
            for row in 1..=self.rows {
                let width = if row == self.rows && self.rows > 1 {
                    61
                } else {
                    100
                };
                SkeletonBlock::Line { width }.render(s);
            }
        });
        crate::view! {
            <div class="kxed-skeleton-paragraph">{body}</div>
        }
        .render_to(sink);
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.loading.get(ctx) {
            if let Some(content) = &self.content {
                content.get(ctx).render(ctx, sink);
            }
            return;
        }
        let mut attrs = AttrBag::new()
            .class("kxed-skeleton")
            .role("status")
            .aria("busy", "true")
            .aria("live", "polite");
        if self.active {
            attrs = attrs.class("kxed-skeleton-active");
        }
        if self.round {
            attrs = attrs.class("kxed-skeleton-round");
        }
        if let Some(size) = self.size.get(ctx).data_value() {
            attrs = attrs.data("kxed-size", size);
        }
        let label = self.label.get(ctx);
        let sr = Lazy::new(|s: &mut RenderSink<'_>| write_screen_reader_text(&label, s));
        let body = Lazy::new(|s2: &mut RenderSink<'_>| {
            if let Some(circle) = self.avatar {
                SkeletonBlock::Avatar { circle }.render(s2);
            }
            self.render_paragraph(s2);
            for block in &self.blocks {
                block.render(s2);
            }
        });
        crate::view! {
            <div ..attrs>
                {sr}
                <div class="kxed-skeleton-body" aria-hidden="true">{body}</div>
            </div>
        }
        .render_to(sink);
        push_style(sink, feedback_style());
    }
}

crate::sdui::schema::impl_schema_render!(Skeleton);
