//! Anchor：页内目录导航。服务端渲染 `<nav>` 加嵌套列表与片段链接，无 JS 时是普通锚点；滚动高亮与带偏移的平滑滚动归 browser `anchor` 扩展。

mod link;
#[cfg(test)]
mod tests;

pub use link::AnchorLink;

use crate::sdui::overlay::state_key;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{push_style, Lazy, RenderSink, RenderSsr};
use link::{has_valid_links, render_list, Level};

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
    /// 侧边指示线。
    #[default]
    Line,
    /// 当前项填充主色。
    Filled,
    /// 当前项浅色底。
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

pub(crate) fn anchor_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/anchor.css")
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

    /// 没有任何合法链接时整个导航不渲染，页面上不会出现空的目录区。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !has_valid_links(&self.links, ctx) {
            return;
        }
        let active = self.active.as_ref().map(|active| active.get(ctx));
        let level = Level {
            depth: 0,
            nested: self.direction == AnchorDirection::Vertical,
            active: active.as_deref(),
        };
        let label = self.label.get(ctx);
        let key = self
            .key
            .as_ref()
            .map_or_else(|| label.clone(), |key| key.get(ctx));
        let livecell_key = format!("anchor:{}", state_key(&key, "anchor"));
        let offset_str = self.offset.to_string();
        let style = format!("--kxed-anchor-offset: {}px", self.offset);
        let sticky = self.sticky.then_some("");
        let list = Lazy::new(|s: &mut RenderSink<'_>| {
            render_list(&self.links, ctx, &level, s);
        });
        crate::view! {
            <nav
                class="kxed-anchor"
                data-livecell-anchor=""
                data-livecell-key={livecell_key.as_str()}
                aria-label={label.as_str()}
                data-direction={self.direction.token()}
                data-variant={self.variant.token()}
                data-offset={offset_str.as_str()}
                style={style.as_str()}
                data-sticky=sticky
            >{list}</nav>
        }
        .render_to(sink);
        push_style(sink, anchor_style());
    }
}

crate::sdui::schema::impl_schema_render!(Anchor);
