//! 时间线的一项：时间标签、圆点与内容。时间标签可同时给出机器可读的 `datetime`，渲染成 `<time>`，读屏软件与翻译工具据此识别时间。

use super::{TIMELINE_CONTENT, TIMELINE_DOT, TIMELINE_ITEM, TIMELINE_LABEL, TIMELINE_RAIL};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure};
use crate::sdui::{Html, HtmlDiv, HtmlLi, HtmlSpan, HtmlTime, TimeDisplay, ToHtml};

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
    viewer_time_zone: bool,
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
            viewer_time_zone: false,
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

    /// 按查看者的时区显示时间标签：`time` 写服务端的 UTC 文本，浏览器 runtime 把带 `Z` 或时差的 `datetime` 换算成本地的 `YYYY-MM-DD HH:mm:ss` 加时区简称；与 `DateColumn::viewer_time_zone` 同名同义。
    pub fn viewer_time_zone(mut self) -> Self {
        self.viewer_time_zone = true;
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

    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visible = Closure::new(move |ctx| !hidden.get(ctx));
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
        let datetime = self
            .datetime
            .as_ref()
            .map(|value| value.get(ctx))
            .filter(|value| !value.is_empty());
        let time = match (datetime, self.viewer_time_zone) {
            (Some(datetime), true) => TimeDisplay::iso(datetime).render(),
            (Some(datetime), false) => {
                let text = self.time.as_ref()?.get(ctx);
                HtmlTime::new()
                    .datetime(datetime)
                    .child(Html::text(&text))
                    .to_html()
            }
            (None, _) => {
                let text = self.time.as_ref()?.get(ctx);
                HtmlTime::new().child(Html::text(&text)).to_html()
            }
        };
        Some(
            HtmlDiv::new()
                .class(TIMELINE_LABEL.default_classes())
                .child(time)
                .to_html(),
        )
    }
}
