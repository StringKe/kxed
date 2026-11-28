//! `Image`：独立图片组件。`src` 走 `is_safe_href` 白名单，被拒或运行期加载失败都回退到 `fallback`；失败回退靠 `data-livecell-hide-broken` 把 `<img>` 藏起来。

use super::media_style;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::widgets::css_length;
use crate::sdui::{Html, HtmlElement, HtmlFigcaption, HtmlFigure, HtmlImg, HtmlSpan, ToHtml};

const IMAGE: ElementKind = ElementKind::new("kxed-image");
const IMAGE_IMG: ElementKind = ElementKind::new("kxed-image-img");
const IMAGE_FALLBACK: ElementKind = ElementKind::new("kxed-image-fallback");
const IMAGE_FIGURE: ElementKind = ElementKind::new("kxed-image-figure");
const IMAGE_CAPTION: ElementKind = ElementKind::new("kxed-image-caption");

/// 对应 CSS `object-fit` 的取值，图片本体加载成功后按它决定如何填充尺寸。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFit {
    Cover,
    Contain,
    Fill,
    None,
    ScaleDown,
}

impl ImageFit {
    const fn css_value(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Contain => "contain",
            Self::Fill => "fill",
            Self::None => "none",
            Self::ScaleDown => "scale-down",
        }
    }
}

pub struct Image {
    src: Closure<String>,
    alt: Closure<String>,
    fit: ImageFit,
    width: Option<u32>,
    height: Option<u32>,
    radius: String,
    caption: Option<Closure<String>>,
    fallback: Option<Closure<Html>>,
}

impl Image {
    /// `alt` 是必填参数：图片缺失或加载失败时，读屏软件仍要有内容可读。
    pub fn make(src: impl IntoClosure<String>, alt: impl IntoClosure<String>) -> Self {
        Self {
            src: src.into_closure(),
            alt: alt.into_closure(),
            fit: ImageFit::Cover,
            width: None,
            height: None,
            radius: "0".to_string(),
            caption: None,
            fallback: None,
        }
    }

    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }

    /// 宽高，单位 CSS 像素；同时写进 `<img>` 的 HTML 属性，图片到达前不会跳版。
    pub fn dimensions(mut self, width: u32, height: u32) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self
    }

    /// 圆角，只放行「数字加单位」的 CSS 长度，其余取值退回直角。
    pub fn radius(mut self, radius: impl Into<String>) -> Self {
        self.radius = css_length(&radius.into()).unwrap_or("0").to_string();
        self
    }

    /// 沿用设计系统的默认圆角。取值是固定字面量，不经用户输入，不需要再过白名单。
    pub fn rounded(mut self) -> Self {
        self.radius = "var(--kxed-radius)".to_string();
        self
    }

    pub fn circle(mut self) -> Self {
        self.radius = "var(--kxed-radius-pill)".to_string();
        self
    }

    pub fn caption(mut self, caption: impl IntoClosure<String>) -> Self {
        self.caption = Some(caption.into_closure());
        self
    }

    /// `src` 缺失、被 `is_safe_href` 拒绝或运行期加载失败时显示的内容，缺省是一个占位图形。
    pub fn fallback(mut self, fallback: impl IntoClosure<Html>) -> Self {
        self.fallback = Some(fallback.into_closure());
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    fn frame_style(&self) -> String {
        let mut style = format!("border-radius:{}", self.radius);
        if let Some(width) = self.width {
            style.push_str(&format!(";width:{width}px"));
        }
        if let Some(height) = self.height {
            style.push_str(&format!(";height:{height}px"));
        }
        style
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let alt = self.alt.get(ctx);
        let source = self.src.get(ctx);
        let safe = !source.is_empty() && crate::sdui::url::is_safe_href(&source);
        let fallback = self
            .fallback
            .as_ref()
            .map_or_else(placeholder_glyph, |fallback| fallback.get(ctx));

        let mut frame = HtmlSpan::new()
            .class(IMAGE.default_classes())
            .attr("style", self.frame_style())
            .role("img")
            .aria("label", alt)
            .child(
                HtmlSpan::new()
                    .class(IMAGE_FALLBACK.default_classes())
                    .aria("hidden", "true")
                    .child(fallback),
            );
        if safe {
            let mut image = HtmlImg::new()
                .class(IMAGE_IMG.default_classes())
                .src(source)
                .alt("")
                .loading("lazy")
                .attr("style", format!("object-fit:{}", self.fit.css_value()))
                .data("livecell-hide-broken", "");
            if let Some(width) = self.width {
                image = image.width(width);
            }
            if let Some(height) = self.height {
                image = image.height(height);
            }
            frame = frame.child(image);
        }
        let frame = frame.to_html();

        let Some(caption) = &self.caption else {
            return frame.style(media_style());
        };
        HtmlFigure::new()
            .class(IMAGE_FIGURE.default_classes())
            .child(frame)
            .child(
                HtmlFigcaption::new()
                    .class(IMAGE_CAPTION.default_classes())
                    .child(Html::text(&caption.get(ctx))),
            )
            .to_html()
            .style(media_style())
    }
}

impl SchemaComponent for Image {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}

/// 默认占位图形：一张斜置的相框加一个裂角，线条取 `currentcolor` 跟随文字色。
fn placeholder_glyph() -> Html {
    HtmlElement::new("svg")
        .attr("xmlns", "http://www.w3.org/2000/svg")
        .attr("viewBox", "0 0 24 24")
        .attr("fill", "none")
        .attr("stroke", "currentcolor")
        .attr("stroke-width", "1.5")
        .attr("stroke-linejoin", "round")
        .child(HtmlElement::new("path").attr("d", "M4 5h16v14H4z"))
        .child(HtmlElement::new("path").attr("d", "M4 16l5-5 4 4 3-3 4 4"))
        .child(
            HtmlElement::new("circle")
                .attr("cx", "8.5")
                .attr("cy", "8.5")
                .attr("r", "1.5"),
        )
        .to_html()
}
