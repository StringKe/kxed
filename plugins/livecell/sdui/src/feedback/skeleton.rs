//! Skeleton：内容到达前按最终版式占位，对标 Ant Skeleton 与 Mantine Skeleton。占位块对读屏隐藏，
//! 外层以 `role="status"` 加 `aria-busy` 宣告「正在加载」；`loading(false)` 时直接渲染真实内容。

use super::{feedback_style, screen_reader_text};
use crate::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaComponent, SchemaSource, Size,
};
use crate::{Html, HtmlDiv, HtmlSpan, ToHtml};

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
    fn render(self) -> Html {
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
        let mut block = HtmlSpan::new().class("kxed-skeleton-block").class(class);
        if let Some(width) = width {
            block = block.attr("style", format!("--kxed-skeleton-width:{width}%"));
        }
        block.to_html()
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
    /// 标题加三行段落，最后一行较短，与 Ant 默认骨架一致。
    pub fn make() -> Self {
        Self {
            avatar: None,
            title: true,
            rows: 3,
            blocks: Vec::new(),
            active: false,
            round: false,
            size: Closure::value(Size::Md),
            label: crate::i18n::msg("sdui-loading"),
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

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }

    fn paragraph(&self) -> Option<Html> {
        if !self.title && self.rows == 0 {
            return None;
        }
        let mut lines = Vec::new();
        if self.title {
            lines.push(SkeletonBlock::Title.render());
        }
        for row in 1..=self.rows {
            let width = if row == self.rows && self.rows > 1 {
                61
            } else {
                100
            };
            lines.push(SkeletonBlock::Line { width }.render());
        }
        Some(
            HtmlDiv::new()
                .class("kxed-skeleton-paragraph")
                .children(lines)
                .to_html(),
        )
    }
}

impl SchemaComponent for Skeleton {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.loading.get(ctx) {
            return self
                .content
                .as_ref()
                .map(|content| content.get(ctx).render(ctx))
                .unwrap_or_default();
        }
        let mut body = HtmlDiv::new()
            .class("kxed-skeleton-body")
            .aria("hidden", "true");
        if let Some(circle) = self.avatar {
            body = body.child(SkeletonBlock::Avatar { circle }.render());
        }
        if let Some(paragraph) = self.paragraph() {
            body = body.child(paragraph);
        }
        body = body.children(self.blocks.iter().map(|block| block.render()));
        let mut root = HtmlDiv::new()
            .class("kxed-skeleton")
            .role("status")
            .aria("busy", "true")
            .aria("live", "polite");
        if self.active {
            root = root.class("kxed-skeleton-active");
        }
        if self.round {
            root = root.class("kxed-skeleton-round");
        }
        if let Some(size) = self.size.get(ctx).data_value() {
            root = root.data("kxed-size", size);
        }
        root.child(screen_reader_text(&self.label.get(ctx)))
            .child(body)
            .to_html()
            .style(feedback_style())
    }
}
