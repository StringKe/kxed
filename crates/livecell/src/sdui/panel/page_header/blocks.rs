//! 帮助弹窗的内容块：图文 `HelpCallout` 与嵌入视频 `HelpVideo`。

use crate::sdui::{AttrBag, AttrBagExt, RenderSink};

/// 图文 Callout 的语义色调。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HelpCalloutTone {
    #[default]
    Info,
    Tip,
    Warning,
}

impl HelpCalloutTone {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Tip => "tip",
            Self::Warning => "warning",
        }
    }
}

/// 帮助弹窗里的图文 Callout 块。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpCallout {
    title: String,
    body: String,
    tone: HelpCalloutTone,
    image_url: Option<String>,
    image_alt: String,
}

impl HelpCallout {
    pub fn make(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            tone: HelpCalloutTone::Info,
            image_url: None,
            image_alt: String::new(),
        }
    }

    pub fn tone(mut self, tone: HelpCalloutTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn image(mut self, url: impl Into<String>, alt: impl Into<String>) -> Self {
        self.image_url = Some(url.into());
        self.image_alt = alt.into();
        self
    }

    pub(super) fn render(&self, sink: &mut RenderSink<'_>) {
        sink.buf
            .push_static("<div class=\"kxed-help-callout\" data-kxed-callout-tone=\"");
        sink.buf.push_static(self.tone.as_str());
        sink.buf
            .push_static("\"><p class=\"kxed-help-callout-title\">");
        sink.buf.push_escaped(&self.title);
        sink.buf
            .push_static("</p><p class=\"kxed-help-callout-body\">");
        sink.buf.push_escaped(&self.body);
        sink.buf.push_static("</p>");
        if let Some(url) = self
            .image_url
            .as_deref()
            .filter(|url| crate::sdui::url::is_safe_href(url))
        {
            sink.buf
                .push_static("<img class=\"kxed-help-callout-image\" src=\"");
            sink.buf.push_attr_escaped(url);
            sink.buf.push_static("\" alt=\"");
            sink.buf.push_attr_escaped(&self.image_alt);
            sink.buf.push_static("\">");
        }
        sink.buf.push_static("</div>");
    }
}

/// 帮助弹窗里的嵌入视频片段（直链 `<video>` 或安全嵌入 `<iframe>`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelpVideo {
    title: String,
    src: String,
    poster: Option<String>,
    caption: Option<String>,
    embed: bool,
}

impl HelpVideo {
    /// 直链视频文件（如 mp4/webm），渲染为 `<video controls>`。
    pub fn make(title: impl Into<String>, src: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            src: src.into(),
            poster: None,
            caption: None,
            embed: false,
        }
    }

    /// 外部视频嵌入页（如 Loom/YouTube embed），渲染为沙箱 `<iframe>`。
    pub fn embed(title: impl Into<String>, src: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            src: src.into(),
            poster: None,
            caption: None,
            embed: true,
        }
    }

    pub fn poster(mut self, url: impl Into<String>) -> Self {
        self.poster = Some(url.into());
        self
    }

    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = Some(caption.into());
        self
    }

    pub(super) fn render(&self, sink: &mut RenderSink<'_>) {
        if !is_safe_media_url(&self.src) {
            return;
        }
        sink.buf.push_static("<figure class=\"kxed-help-video\">");
        if self.embed {
            let attrs = AttrBag::new()
                .class("kxed-help-video-frame")
                .attr("src", &self.src)
                .title(&self.title)
                .attr("loading", "lazy")
                .attr(
                    "sandbox",
                    "allow-scripts allow-same-origin allow-presentation",
                );
            sink.buf.push_static("<iframe");
            attrs.write_to(sink.buf);
            sink.buf.push_static("></iframe>");
        } else {
            let mut attrs = AttrBag::new()
                .class("kxed-help-video-player")
                .attr("src", &self.src)
                .attr("controls", "")
                .attr("preload", "metadata")
                .aria("label", &self.title);
            if let Some(poster) = self.poster.as_deref().filter(|u| is_safe_media_url(u)) {
                attrs = attrs.attr("poster", poster);
            }
            sink.buf.push_static("<video");
            attrs.write_to(sink.buf);
            sink.buf.push_static("></video>");
        }
        if let Some(caption) = &self.caption {
            sink.buf
                .push_static("<figcaption class=\"kxed-help-video-caption\">");
            sink.buf.push_escaped(caption);
            sink.buf.push_static("</figcaption>");
        }
        sink.buf.push_static("</figure>");
    }
}

fn is_safe_media_url(url: &str) -> bool {
    let trimmed = url.trim();
    crate::sdui::url::is_safe_href(trimmed)
        && (trimmed.starts_with('/') || trimmed.starts_with("https://"))
}

/// 帮助弹窗内容块。
#[derive(Clone)]
pub enum HelpContent {
    Callout(HelpCallout),
    Video(HelpVideo),
    RawHtml(String),
}

impl HelpContent {
    pub(super) fn render(&self, sink: &mut RenderSink<'_>) {
        match self {
            Self::Callout(callout) => callout.render(sink),
            Self::Video(video) => video.render(sink),
            Self::RawHtml(html) => sink.buf.push_raw(html),
        }
    }
}
