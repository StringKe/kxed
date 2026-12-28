//! `Image`：独立图片组件。`src` 走 `is_safe_img_src` 白名单（`is_safe_href` 加 `data:image/`，含 SVG，应用 CSP 须允许 `img-src data:`），被拒或运行期加载失败都回退到 `fallback`；失败回退靠 `data-livecell-hide-broken` 把 `<img>` 藏起来。

use super::media_style;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent, SchemaNode,
};
use crate::sdui::widgets::css_length;
use crate::sdui::{Lazy, RenderSink, RenderSsr, push_style, view};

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
        match (self.width, self.height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => {
                style.push_str(&format!(
                    ";width:{width}px;max-height:{height}px;aspect-ratio:{width}/{height}"
                ));
            }
            _ => {
                if let Some(width) = self.width {
                    style.push_str(&format!(";width:{width}px"));
                }
                if let Some(height) = self.height {
                    style.push_str(&format!(";height:{height}px"));
                }
            }
        }
        style
    }

    fn render_frame(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let alt = self.alt.get(ctx);
        let source = self.src.get(ctx);
        let safe = !source.is_empty() && crate::url::is_safe_img_src(&source);
        if safe {
            crate::sdui::bundles::push_ui_extras(sink);
        }
        let image_class = IMAGE.default_classes();
        let frame_style = self.frame_style();
        let sized = (self.width.is_some() && self.height.is_some()).then_some("");
        let fallback_class = IMAGE_FALLBACK.default_classes();
        let img_class = IMAGE_IMG.default_classes();
        let img_style = format!("object-fit:{}", self.fit.css_value());
        let width = self.width.map(|w| w.to_string());
        let height = self.height.map(|h| h.to_string());

        let source_ref = source.as_str();
        let img_style_ref = img_style.as_str();
        let width_ref = width.as_deref();
        let height_ref = height.as_deref();
        let decorative = alt.trim().is_empty();
        let role = (!decorative).then_some("img");
        let aria_label = (!decorative).then_some(alt.as_str());
        let aria_hidden = decorative.then_some("true");

        view! {
            <span
                class={image_class}
                style={&frame_style}
                data-kxed-sized={sized}
                role={role}
                aria-label={aria_label}
                aria-hidden={aria_hidden}
            >
                <span class={fallback_class} aria-hidden="true">
                    {Lazy::new(|s| match &self.fallback {
                        Some(fallback) => fallback.render(ctx, s),
                        None => crate::sdui::icons::image().render_to(s),
                    })}
                </span>
                @if safe {
                    <img
                        class={img_class}
                        src={source_ref}
                        alt=""
                        loading="lazy"
                        style={img_style_ref}
                        data-livecell-hide-broken=""
                        width={width_ref}
                        height={height_ref}
                    >
                }
            </span>
        }
        .render_to(sink);
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(caption) = &self.caption else {
            self.render_frame(ctx, sink);
            push_style(sink, media_style());
            return;
        };
        let figure_class = IMAGE_FIGURE.default_classes();
        let caption_class = IMAGE_CAPTION.default_classes();
        let caption_text = caption.get(ctx);
        view! {
            <figure class={figure_class}>
                {Lazy::new(|s| self.render_frame(ctx, s))}
                <figcaption class={caption_class}>{&caption_text}</figcaption>
            </figure>
        }
        .render_to(sink);
        push_style(sink, media_style());
    }
}

crate::sdui::schema::impl_schema_render!(Image);
