//! `QrCode`：通用二维码展示组件，支持传入文本/URI 自动在服务端本地渲染 SVG，或直接包裹调用方预渲染的 SVG/HTML。

use super::{display_style, render_qr_svg};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{PreEscaped, RenderSsr, stylesheet, view};

enum QrSource {
    Data(Closure<String>),
    PreRendered(Closure<PreEscaped<String>>),
}

/// 通用二维码展示组件。固定白底黑码以保障暗色主题下的扫码对比度，不依赖任何第三方二维码外链。
pub struct QrCode {
    source: QrSource,
    label: Option<Closure<String>>,
    caption: Option<Closure<String>>,
    frame_class: Option<Closure<String>>,
}

impl QrCode {
    /// 传入文本或 URI（如 `tg://login?token=...`、`otpauth://...`），在服务端本地编码为 SVG 展示。
    pub fn make(value: impl IntoClosure<String>) -> Self {
        Self {
            source: QrSource::Data(value.into_closure()),
            label: None,
            caption: None,
            frame_class: None,
        }
    }

    /// 传入调用方已渲染好的二维码片段（如自定义 `<svg>` 或 `<img>` data URI）。
    pub fn from_svg(svg: impl IntoClosure<PreEscaped<String>>) -> Self {
        Self {
            source: QrSource::PreRendered(svg.into_closure()),
            label: None,
            caption: None,
            frame_class: None,
        }
    }

    /// 无障碍标签（写入 `<svg aria-label>`）。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    /// 二维码下方的辅助说明文字。
    pub fn caption(mut self, caption: impl IntoClosure<String>) -> Self {
        self.caption = Some(caption.into_closure());
        self
    }

    /// 覆盖二维码外框 CSS 类名；未设置时使用 `.kxed-qr-frame`。
    pub fn frame_class(mut self, class: impl IntoClosure<String>) -> Self {
        self.frame_class = Some(class.into_closure());
        self
    }

    pub(super) fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let label = self
            .label
            .as_ref()
            .map(|l| l.get(ctx))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "QR Code".to_owned());
        let caption = self
            .caption
            .as_ref()
            .map(|c| c.get(ctx))
            .filter(|s| !s.is_empty());
        let frame_class = self
            .frame_class
            .as_ref()
            .map(|c| c.get(ctx))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "kxed-qr-frame".to_owned());
        let rendered = match &self.source {
            QrSource::Data(data) => {
                let raw = data.get(ctx);
                if raw.is_empty() {
                    None
                } else {
                    render_qr_svg(&raw, &label)
                }
            }
            QrSource::PreRendered(svg) => {
                let html = svg.get(ctx);
                (!html.0.is_empty()).then_some(html)
            }
        };
        let style = stylesheet(display_style());
        view! {
            {style}
            <div class="kxed-qr">
                @if let Some(svg) = &rendered {
                    <div class={frame_class.as_str()}>{svg}</div>
                }
                @if let Some(caption) = &caption {
                    <p class="kxed-qr-caption">{caption.as_str()}</p>
                }
            </div>
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdui::render_to_string;
    use crate::sdui::schema::SchemaComponent;

    #[test]
    fn renders_qr_svg_from_telegram_login_uri() {
        let ctx = ClosureCtx::empty();
        let component = QrCode::make("tg://login?token=AQIDBAUGBwgJCgsMDQ4PEA")
            .label("Telegram 登录二维码")
            .caption("请使用手机 Telegram 扫码登录");
        let html = render_to_string(|sink| component.render_schema(&ctx, sink));
        assert!(html.contains("class=\"kxed-qr\""));
        assert!(html.contains("class=\"kxed-qr-frame\""));
        assert!(html.contains("aria-label=\"Telegram 登录二维码\""));
        assert!(html.contains("<svg "));
        assert!(html.contains("请使用手机 Telegram 扫码登录"));
    }

    #[test]
    fn renders_pre_rendered_svg_with_custom_frame_class() {
        let ctx = ClosureCtx::empty();
        let component = QrCode::from_svg(PreEscaped("<svg id=\"custom\"></svg>".to_owned()))
            .frame_class("kxed-totp-qr");
        let html = render_to_string(|sink| component.render_schema(&ctx, sink));
        assert!(html.contains("class=\"kxed-totp-qr\""));
        assert!(html.contains("<svg id=\"custom\"></svg>"));
    }

    #[test]
    fn omits_frame_when_data_exceeds_qr_capacity() {
        let ctx = ClosureCtx::empty();
        let huge = "a".repeat(600);
        let component = QrCode::make(huge).caption("二维码内容超长");
        let html = render_to_string(|sink| component.render_schema(&ctx, sink));
        assert!(!html.contains("<svg "));
        assert!(html.contains("二维码内容超长"));
    }
}
