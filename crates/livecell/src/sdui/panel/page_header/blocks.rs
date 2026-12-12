//! 帮助弹窗的内容块：图文 `HelpCallout` 与嵌入视频 `HelpVideo`。

use crate::sdui::{view, AttrBag, AttrBagExt, RenderSink, RenderSsr};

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
        let tone = self.tone.as_str();
        let title = self.title.as_str();
        let body = self.body.as_str();
        let image_url = self
            .image_url
            .as_deref()
            .filter(|url| crate::sdui::url::is_safe_href(url));
        let image_alt = self.image_alt.as_str();
        view! {
            <div class="kxed-help-callout" data-kxed-callout-tone={tone}>
                <p class="kxed-help-callout-title">{title}</p>
                <p class="kxed-help-callout-body">{body}</p>
                @if let Some(url) = image_url {
                    <img class="kxed-help-callout-image" src={url} alt={image_alt}>
                }
            </div>
        }
        .render_to(sink);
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
        let iframe_attrs = AttrBag::new()
            .class("kxed-help-video-frame")
            .attr("src", &self.src)
            .title(&self.title)
            .attr("loading", "lazy")
            .attr(
                "sandbox",
                "allow-scripts allow-same-origin allow-presentation",
            );
        let mut video_attrs = AttrBag::new()
            .class("kxed-help-video-player")
            .attr("src", &self.src)
            .attr("controls", "")
            .attr("preload", "metadata")
            .aria("label", &self.title);
        if let Some(poster) = self.poster.as_deref().filter(|u| is_safe_media_url(u)) {
            video_attrs = video_attrs.attr("poster", poster);
        }
        let iframe_attrs_ref = &iframe_attrs;
        let video_attrs_ref = &video_attrs;
        let embed = self.embed;
        let caption = self.caption.as_deref();
        view! {
            <figure class="kxed-help-video">
                @if embed {
                    <iframe ..iframe_attrs_ref></iframe>
                } else {
                    <video ..video_attrs_ref></video>
                }
                @if let Some(caption) = caption {
                    <figcaption class="kxed-help-video-caption">{caption}</figcaption>
                }
            </figure>
        }
        .render_to(sink);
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
