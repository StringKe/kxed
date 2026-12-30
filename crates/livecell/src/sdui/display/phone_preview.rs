//! PhonePreview：手机外框里的 iframe 预览。页面按固定逻辑宽度排版，外框随容器收窄、整页等比缩小，不放大。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::sdui::url::is_safe_href;
use crate::sdui::{
    AttrBag, AttrBagExt, EmptyState, Lazy, RenderSink, RenderSsr, content_hash, push_style,
};

const DEFAULT_WIDTH: u16 = 390;
/// 默认宽度对应的屏高；改宽度时高度按同一比例换算。
const DEFAULT_HEIGHT: u32 = 844;

enum Source {
    Url(Closure<String>),
    Html(Closure<String>),
}

pub struct PhonePreview {
    title: Closure<String>,
    source: Option<Source>,
    width: u16,
    sandbox: String,
    empty_message: Option<Closure<String>>,
}

impl PhonePreview {
    /// `title` 是 iframe 的可读名称，同一页有多个预览时要各不相同。
    pub fn make(title: impl IntoClosure<String>) -> Self {
        Self {
            title: title.into_closure(),
            source: None,
            width: DEFAULT_WIDTH,
            sandbox: String::new(),
            empty_message: None,
        }
    }

    /// 没有可预览内容时空状态里的那句话，缺省是通用的「暂无数据」。
    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_message = Some(message.into_closure());
        self
    }

    /// 预览的地址，接受 http、https 与相对地址，为空或其他协议时显示空状态。与 `srcdoc` 以后调用者为准。跨源地址要应用的 CSP 用 `frame-src` 放行，被嵌的页面也要允许本站嵌入。
    pub fn src(mut self, url: impl IntoClosure<String>) -> Self {
        self.source = Some(Source::Url(url.into_closure()));
        self
    }

    /// 内联的 HTML 文档，为空时显示空状态。它沿用本页的 CSP，内联脚本因此不执行。
    pub fn srcdoc(mut self, html: impl IntoClosure<String>) -> Self {
        self.source = Some(Source::Html(html.into_closure()));
        self
    }

    /// 页面排版用的逻辑宽度（CSS 像素），默认 390。
    pub fn width(mut self, width: u16) -> Self {
        self.width = width.max(1);
        self
    }

    /// iframe 的 `sandbox` 取值，默认空串即全部限制，放宽时写如 `"allow-scripts allow-forms"`。同源页面同时给 `allow-scripts` 与 `allow-same-origin` 时能自行解除沙箱。
    pub fn sandbox(mut self, tokens: impl Into<String>) -> Self {
        self.sandbox = tokens.into();
        self
    }

    pub(super) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let title = self.title.get(ctx);
        let document = match &self.source {
            Some(Source::Url(url)) => Some(("src", url.get(ctx)))
                .filter(|(_, url)| !url.trim().is_empty() && is_safe_href(url)),
            Some(Source::Html(html)) => {
                Some(("srcdoc", html.get(ctx))).filter(|(_, html)| !html.trim().is_empty())
            }
            None => None,
        };
        // morph 不改写 srcdoc，新的 sandbox 也要重新载入才生效：内容进 key，变了整个换掉 iframe，没变原地保留。
        let frame = document.map(|(name, value)| {
            let key = content_hash(&format!("{}\0{name}\0{value}", self.sandbox));
            AttrBag::new()
                .title(title.as_str())
                .attr("sandbox", self.sandbox.as_str())
                .attr("referrerpolicy", "no-referrer")
                // 一页多个预览时，视口外的等滚到附近再载入；对 srcdoc 同样生效。
                .attr("loading", "lazy")
                .attr("data-livecell-key", format!("phone-preview-frame-{key:x}"))
                .attr(name, value)
        });
        let height = u32::from(self.width) * DEFAULT_HEIGHT / u32::from(DEFAULT_WIDTH);
        // 外层的 key 只认 title：前面插进别的元素时按 key 找回本组件，iframe 不会因为换了位置而重载。
        let attrs = AttrBag::new()
            .class("kxed-phone-preview")
            .attr(
                "style",
                format!(
                    "--kxed-phone-width:{};--kxed-phone-height:{height}",
                    self.width
                ),
            )
            .attr(
                "data-livecell-key",
                format!("phone-preview-{:x}", content_hash(&title)),
            );
        let screen = Lazy::new(|s: &mut RenderSink<'_>| match &frame {
            Some(frame) => {
                let frame = frame.clone();
                crate::view! { <iframe ..frame></iframe> }.render_to(s);
            }
            None => {
                let mut empty = EmptyState::make().simple();
                if let Some(message) = &self.empty_message {
                    empty = empty.description(message.get(ctx));
                }
                empty.render_schema(ctx, s);
            }
        });
        push_style(sink, display_style());
        crate::view! {
            <div ..attrs>
                <div class="kxed-phone-preview-screen">{screen}</div>
            </div>
        }
        .render_to(sink);
    }
}
