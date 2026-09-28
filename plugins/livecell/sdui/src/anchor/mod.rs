//! Anchor：页内目录导航，对标 Ant Design Anchor 与 Mantine TableOfContents。服务端渲染
//! `<nav>` 加嵌套列表与片段链接，无 JS 时是普通锚点；滚动高亮与带偏移的平滑滚动归 browser `anchor` 扩展。

mod link;
#[cfg(test)]
mod tests;

pub use link::AnchorLink;

use crate::overlay::state_key;
use crate::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::{Html, HtmlNav, ToHtml};
use link::{list, render_links, Level};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnchorDirection {
    #[default]
    Vertical,
    /// 横向只渲染顶层链接，子项不出现。
    Horizontal,
}

impl AnchorDirection {
    pub const fn token(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::Horizontal => "horizontal",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnchorVariant {
    /// 侧边指示线，对标 Ant Anchor。
    #[default]
    Line,
    /// 当前项填充主色，对标 Mantine TableOfContents 的 filled。
    Filled,
    /// 当前项浅色底，对标 Mantine TableOfContents 的 light。
    Light,
}

impl AnchorVariant {
    pub const fn token(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Filled => "filled",
            Self::Light => "light",
        }
    }
}

pub(crate) fn anchor_style() -> crate::Style {
    crate::style!(file: "assets/anchor.css")
}

pub struct Anchor {
    label: Closure<String>,
    key: Option<Closure<String>>,
    links: Vec<AnchorLink>,
    active: Option<Closure<String>>,
    direction: AnchorDirection,
    variant: AnchorVariant,
    offset: u32,
    sticky: bool,
}

impl Anchor {
    /// `label` 写进 `<nav>` 的 `aria-label`，同页有多个导航区时读屏靠它区分。
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            key: None,
            links: Vec::new(),
            active: None,
            direction: AnchorDirection::default(),
            variant: AnchorVariant::default(),
            offset: 0,
            sticky: false,
        }
    }

    /// morph 身份。默认取 `label`，同页出现同名目录时用它区分。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn link(mut self, link: AnchorLink) -> Self {
        self.links.push(link);
        self
    }

    pub fn links(mut self, links: impl IntoIterator<Item = AnchorLink>) -> Self {
        self.links.extend(links);
        self
    }

    /// 首次渲染时标记为当前的目标 id。浏览器接管后以滚动位置为准。
    pub fn active(mut self, id: impl IntoClosure<String>) -> Self {
        self.active = Some(id.into_closure());
        self
    }

    pub fn direction(mut self, direction: AnchorDirection) -> Self {
        self.direction = direction;
        self
    }

    pub fn horizontal(self) -> Self {
        self.direction(AnchorDirection::Horizontal)
    }

    pub fn variant(mut self, variant: AnchorVariant) -> Self {
        self.variant = variant;
        self
    }

    /// 顶部固定栏的高度（px）。点击滚动时目标停在它下方，滚动高亮以同一条线判定。
    pub fn offset(mut self, pixels: u32) -> Self {
        self.offset = pixels;
        self
    }

    /// 目录随页面滚动时贴在视口顶部 `offset` 处。
    pub fn sticky(mut self) -> Self {
        self.sticky = true;
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    /// 没有任何合法链接时整个导航不渲染，页面上不会出现空的目录区。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let active = self.active.as_ref().map(|active| active.get(ctx));
        let level = Level {
            depth: 0,
            nested: self.direction == AnchorDirection::Vertical,
            active: active.as_deref(),
        };
        let rows = render_links(&self.links, ctx, &level);
        if rows.is_empty() {
            return Html::default();
        }
        let label = self.label.get(ctx);
        let key = self
            .key
            .as_ref()
            .map_or_else(|| label.clone(), |key| key.get(ctx));
        let mut nav = HtmlNav::new()
            .class("kxed-anchor")
            .data("livecell-anchor", "")
            .data(
                "livecell-key",
                format!("anchor:{}", state_key(&key, "anchor")),
            )
            .aria("label", label)
            .data("direction", self.direction.token())
            .data("variant", self.variant.token())
            .data("offset", self.offset.to_string())
            .attr("style", format!("--kxed-anchor-offset: {}px", self.offset));
        if self.sticky {
            nav = nav.data("sticky", "");
        }
        nav.child(list(rows)).to_html().style(anchor_style())
    }
}

impl SchemaComponent for Anchor {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}
