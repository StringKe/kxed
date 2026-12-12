use super::EventCtx;
use crate::runtime::FrameSink;
use crate::{AssetCollector, HtmlBuffer, RenderSink, RenderSsr};

impl EventCtx<'_> {
    /// 在事件处理中途把片段推给本页，接到 `lc-{target}` 元素末尾，帧早于事件回执到达；
    /// 一个事件至多单独送出 256 帧，之后的片段与没有 WebSocket 时的片段一起随回执送达。
    pub fn append_html(&mut self, target: impl Into<String>, view: impl RenderSsr) {
        let target = target.into();
        let mut buf = HtmlBuffer::new();
        let mut assets = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut assets);
        view.render_to(&mut sink);
        let html = buf.into_string();
        let view_assets = assets.finish();
        // 已有片段排队等回执时，后面的片段也排队，浏览器看到的追加顺序与调用顺序一致。
        let (target, html, view_assets) = match (&mut self.frames, self.appended.is_empty()) {
            (Some(frames), true) => match frames.send(target, html, view_assets) {
                Ok(()) => return,
                Err(returned) => returned,
            },
            _ => (target, html, view_assets),
        };
        self.retained_view_assets.extend_assets(&view_assets);
        match self
            .appended
            .iter_mut()
            .find(|(queued, _)| *queued == target)
        {
            Some((_, queued)) => queued.push_str(&html),
            None => self.appended.push((target, html)),
        }
    }

    pub(crate) fn with_frames(mut self, frames: Option<FrameSink>) -> Self {
        self.frames = frames;
        self
    }
}
