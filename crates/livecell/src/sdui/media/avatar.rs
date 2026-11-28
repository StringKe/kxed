//! `Avatar`：图片头像，图片缺失或加载失败时回退到首字母。图片与首字母同时渲染在同一个 grid 单元格里，`data-livecell-hide-broken` 只是把失败的 `<img>` 藏起来，底下的首字母自然露出。

use super::{media_style, stable_hash};
use super::{AVATAR, AVATAR_FALLBACK, AVATAR_IMAGE, AVATAR_SQUARE};
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, ElementKind, IntoClosure, SchemaComponent, Size,
};
use crate::sdui::{Html, HtmlImg, HtmlSpan, ToHtml};

/// 首字母背景色的候选语义色，不含 `Gray`：灰色专留给取不出任何字母的空名字。
const PALETTE: [Color; 5] = [
    Color::Primary,
    Color::Success,
    Color::Warning,
    Color::Danger,
    Color::Info,
];

pub struct Avatar {
    src: Option<Closure<String>>,
    name: Closure<String>,
    alt: Option<Closure<String>>,
    color: Option<Closure<Color>>,
    pub(crate) size: Closure<Size>,
    pub(crate) circle: bool,
}

impl Avatar {
    /// `name` 同时是首字母、默认 `alt` 与取色哈希的来源。
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            src: None,
            name: name.into_closure(),
            alt: None,
            color: None,
            size: Closure::value(Size::Md),
            circle: true,
        }
    }

    pub fn src(mut self, src: impl IntoClosure<String>) -> Self {
        self.src = Some(src.into_closure());
        self
    }

    /// 覆盖默认 `alt`，缺省取 `name`。
    pub fn alt(mut self, alt: impl IntoClosure<String>) -> Self {
        self.alt = Some(alt.into_closure());
        self
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 方形头像，默认是圆形。
    pub fn square(mut self) -> Self {
        self.circle = false;
        self
    }

    /// 覆盖按名字哈希得到的首字母背景色。
    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = Some(color.into_closure());
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    /// 供 `AvatarGroup` 在同一次求值上下文里内联渲染每个头像。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let name = self.name.get(ctx);
        let label = self.resolved_label(ctx);
        let color = self
            .color
            .as_ref()
            .map_or_else(|| avatar_color(&name), |color| color.get(ctx));
        let mut root = HtmlSpan::new()
            .class(AVATAR.default_classes())
            .class(color.class())
            .role("img")
            .aria("label", label);
        if let Some(size) = self.size.get(ctx).data_value() {
            root = root.data(Size::DATA, size);
        }
        if !self.circle {
            root = root.class(AVATAR_SQUARE.default_classes());
        }
        root = root.child(
            HtmlSpan::new()
                .class(AVATAR_FALLBACK.default_classes())
                .aria("hidden", "true")
                .child(Html::text(&initials(&name))),
        );
        if let Some(src) = &self.src {
            let source = src.get(ctx);
            if !source.is_empty() && crate::sdui::url::is_safe_href(&source) {
                root = root.child(
                    HtmlImg::new()
                        .class(AVATAR_IMAGE.default_classes())
                        .src(source)
                        .alt("")
                        .loading("lazy")
                        .data("livecell-hide-broken", ""),
                );
            }
        }
        root.to_html().style(media_style())
    }

    /// `alt` 缺省时用 `name`；`AvatarGroup` 用它拼折叠徽标的 tooltip 文字。
    pub(crate) fn resolved_label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.alt {
            Some(alt) => alt.get(ctx),
            None => self.name.get(ctx),
        }
    }
}

/// 与 `Avatar` 同一套几何与图片失败回退的装饰性头像，整块 `aria-hidden`：可访问名由所在控件给出，例如用户菜单触发器上的显示名。`slot` 是调用方的主题槽位 class。
pub(crate) fn decorative(initials: &str, src: Option<&str>, size: Size, slot: ElementKind) -> Html {
    let mut root = HtmlSpan::new()
        .class(AVATAR.default_classes())
        .class(slot.default_classes())
        .aria("hidden", "true");
    if let Some(size) = size.data_value() {
        root = root.data(Size::DATA, size);
    }
    root = root.child(
        HtmlSpan::new()
            .class(AVATAR_FALLBACK.default_classes())
            .child(Html::text(initials)),
    );
    if let Some(src) = src.filter(|src| !src.is_empty() && crate::sdui::url::is_safe_href(src)) {
        root = root.child(
            HtmlImg::new()
                .class(AVATAR_IMAGE.default_classes())
                .src(src)
                .alt("")
                .loading("lazy")
                .data("livecell-hide-broken", ""),
        );
    }
    root.to_html().style(media_style())
}

impl SchemaComponent for Avatar {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}

/// 最多取两个词的首字母，取不出任何字母时退回 `?`，头像永远有内容可显示。
fn initials(name: &str) -> String {
    let letters: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if letters.is_empty() {
        "?".to_string()
    } else {
        letters
    }
}

/// 空名字没有稳定可言，统一退回中性色；其余按哈希取余落进语义色候选表。
fn avatar_color(name: &str) -> Color {
    if name.trim().is_empty() {
        return Color::Gray;
    }
    let index = (stable_hash(name) % PALETTE.len() as u64) as usize;
    PALETTE[index]
}
