//! 时间线的一项：时间标签、圆点与内容。时间标签可同时给出机器可读的 `datetime`，
//! 渲染成 `<time>`，读屏软件与翻译工具据此识别时间。

use super::{TIMELINE_CONTENT, TIMELINE_DOT, TIMELINE_ITEM, TIMELINE_LABEL, TIMELINE_RAIL};
use crate::schema::{Closure, ClosureCtx, Color, IntoClosure};
use crate::{Html, HtmlDiv, HtmlLi, HtmlSpan, HtmlTime, ToHtml};

/// 内容落在时间轴的哪一侧。`End` 是内容在轴右侧（书写方向的结束侧）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineSide {
    Start,
    End,
}

impl TimelineSide {
    pub(super) const fn class(self) -> &'static str {
        match self {
            Self::Start => "kxed-timeline-item-start",
            Self::End => "kxed-timeline-item-end",
        }
    }
}

pub struct TimelineItem {
    content: Closure<Html>,
    title: Option<Closure<String>>,
    time: Option<Closure<String>>,
    datetime: Option<Closure<String>>,
    color: Option<Closure<Color>>,
    dot: Option<Closure<Html>>,
    side: Option<TimelineSide>,
    visible: Closure<bool>,
}

impl TimelineItem {
    /// 内容是纯文本，经 `Html::text` 转义。需要富内容时用 `content`。
    pub fn make(text: impl IntoClosure<String>) -> Self {
        let text = text.into_closure();
        Self::content(move |ctx: &ClosureCtx<'_>| Html::text(&text.get(ctx)))
    }

    pub fn content(content: impl IntoClosure<Html>) -> Self {
        Self {
            content: content.into_closure(),
            title: None,
            time: None,
            datetime: None,
            color: None,
            dot: None,
            side: None,
            visible: Closure::value(true),
        }
    }

    /// 内容上方的一行加粗标题。
    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = Some(title.into_closure());
        self
    }

    /// 时间标签，排在时间轴的另一侧。
    pub fn time(mut self, label: impl IntoClosure<String>) -> Self {
        self.time = Some(label.into_closure());
        self
    }

    /// 机器可读时间，写进 `<time datetime>`，通常是 RFC 3339 字符串。
    pub fn datetime(mut self, datetime: impl IntoClosure<String>) -> Self {
        self.datetime = Some(datetime.into_closure());
        self
    }

    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = Some(color.into_closure());
        self
    }

    /// 自定义圆点内容，例如图标。圆点是装饰，状态要写进内容文字里。
    pub fn dot(mut self, dot: impl IntoClosure<Html>) -> Self {
        self.dot = Some(dot.into_closure());
        self
    }

    /// 交替布局下固定本项所在侧。
    pub fn side(mut self, side: TimelineSide) -> Self {
        self.side = Some(side);
        self
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    pub(super) fn is_visible(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.visible.get(ctx)
    }

    pub(super) const fn fixed_side(&self) -> Option<TimelineSide> {
        self.side
    }

    pub(super) fn render(&self, ctx: &ClosureCtx<'_>, side: TimelineSide) -> Html {
        let mut item = HtmlLi::new()
            .class(TIMELINE_ITEM.default_classes())
            .class(side.class());
        if let Some(label) = self.label(ctx) {
            item = item.child(label);
        }
        let mut dot = HtmlSpan::new().class(TIMELINE_DOT.default_classes());
        if let Some(color) = &self.color {
            dot = dot.class(color.get(ctx).class());
        }
        if let Some(icon) = &self.dot {
            dot = dot.class("kxed-timeline-dot-custom").child(icon.get(ctx));
        }
        let mut content = HtmlDiv::new().class(TIMELINE_CONTENT.default_classes());
        if let Some(title) = &self.title {
            content = content.child(
                HtmlSpan::new()
                    .class("kxed-timeline-title")
                    .child(Html::text(&title.get(ctx))),
            );
        }
        item.child(
            HtmlDiv::new()
                .class(TIMELINE_RAIL.default_classes())
                .aria("hidden", "true")
                .child(dot),
        )
        .child(content.child(self.content.get(ctx)))
        .to_html()
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let text = self.time.as_ref()?.get(ctx);
        let mut time = HtmlTime::new().child(Html::text(&text));
        if let Some(datetime) = &self.datetime {
            let datetime = datetime.get(ctx);
            if !datetime.is_empty() {
                time = time.datetime(datetime);
            }
        }
        Some(
            HtmlDiv::new()
                .class(TIMELINE_LABEL.default_classes())
                .child(time)
                .to_html(),
        )
    }
}
