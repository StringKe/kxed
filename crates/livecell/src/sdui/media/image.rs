//! `Image`：独立图片组件。`src` 走 `is_safe_href` 白名单，被拒或运行期加载失败都回退到 `fallback`；失败回退靠 `data-livecell-hide-broken` 把 `<img>` 藏起来。

use super::media_style;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent, SchemaNode};
use crate::sdui::widgets::css_length;
use crate::sdui::{push_style, RenderSink, RenderSsr};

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
    fallback: Option<SchemaNode>,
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
    pub fn fallback(mut self, fallback: impl SchemaComponent) -> Self {
        self.fallback = Some(SchemaNode::component(fallback));
        self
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

    fn render_frame(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let alt = self.alt.get(ctx);
        let source = self.src.get(ctx);
        let safe = !source.is_empty() && crate::sdui::url::is_safe_href(&source);

        sink.buf.push_static("<span class=\"");
        sink.buf.push_attr_escaped(IMAGE.default_classes());
        sink.buf.push_static("\" style=\"");
        sink.buf.push_attr_escaped(&self.frame_style());
        sink.buf.push_static("\" role=\"img\" aria-label=\"");
        sink.buf.push_attr_escaped(&alt);
        sink.buf.push_static("\"><span class=\"");
        sink.buf
            .push_attr_escaped(IMAGE_FALLBACK.default_classes());
        sink.buf.push_static("\" aria-hidden=\"true\">");
        match &self.fallback {
            Some(fallback) => fallback.render(ctx, sink),
            None => crate::sdui::icons::image().render_to(sink),
        }
        sink.buf.push_static("</span>");
        if safe {
            sink.buf.push_static("<img class=\"");
            sink.buf.push_attr_escaped(IMAGE_IMG.default_classes());
            sink.buf.push_static("\" src=\"");
            sink.buf.push_attr_escaped(&source);
            sink.buf.push_static("\" alt=\"\" loading=\"lazy\" style=\"object-fit:");
            sink.buf.push_static(self.fit.css_value());
            sink.buf.push_static("\" data-livecell-hide-broken=\"\"");
            if let Some(width) = self.width {
                sink.buf.push_static(" width=\"");
                sink.buf.push_u64(u64::from(width));
                sink.buf.push_static("\"");
            }
            if let Some(height) = self.height {
                sink.buf.push_static(" height=\"");
                sink.buf.push_u64(u64::from(height));
                sink.buf.push_static("\"");
            }
            sink.buf.push_static(">");
        }
        sink.buf.push_static("</span>");
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(caption) = &self.caption else {
            self.render_frame(ctx, sink);
            push_style(sink, media_style());
            return;
        };
        sink.buf.push_static("<figure class=\"");
        sink.buf.push_attr_escaped(IMAGE_FIGURE.default_classes());
        sink.buf.push_static("\">");
        self.render_frame(ctx, sink);
        sink.buf.push_static("<figcaption class=\"");
        sink.buf.push_attr_escaped(IMAGE_CAPTION.default_classes());
        sink.buf.push_static("\">");
        sink.buf.push_escaped(&caption.get(ctx));
        sink.buf.push_static("</figcaption></figure>");
        push_style(sink, media_style());
    }
}

crate::sdui::schema::impl_schema_render!(Image);
