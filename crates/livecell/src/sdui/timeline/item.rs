//! 时间线的一项：时间标签、圆点与内容。时间标签可同时给出机器可读的 `datetime`，渲染成 `<time>`，读屏软件与翻译工具据此识别时间。

use super::{TIMELINE_CONTENT, TIMELINE_DOT, TIMELINE_ITEM, TIMELINE_LABEL, TIMELINE_RAIL};
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent, SchemaNode};
use crate::sdui::{view, Lazy, RenderSink, RenderSsr, TimeDisplay};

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
    content: SchemaNode,
    title: Option<Closure<String>>,
    time: Option<Closure<String>>,
    datetime: Option<Closure<String>>,
    viewer_time_zone: bool,
    color: Option<Closure<Color>>,
    dot: Option<SchemaNode>,
    side: Option<TimelineSide>,
    visible: Closure<bool>,
}

struct EscapedText(Closure<String>);

impl SchemaComponent for EscapedText {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(&self.0.get(ctx));
    }
}

impl TimelineItem {
    /// 内容是纯文本，经 `HtmlBuffer::push_escaped` 转义。需要富内容时用 `content`。
    pub fn make(text: impl IntoClosure<String>) -> Self {
        Self::content(EscapedText(text.into_closure()))
    }

    pub fn content(content: impl SchemaComponent) -> Self {
        Self {
            content: SchemaNode::component(content),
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
    pub fn dot(mut self, dot: impl SchemaComponent) -> Self {
        self.dot = Some(SchemaNode::component(dot));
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

    pub(super) fn render(
        &self,
        ctx: &ClosureCtx<'_>,
        side: TimelineSide,
        sink: &mut RenderSink<'_>,
    ) {
        let item_class = format!("{} {}", TIMELINE_ITEM.default_classes(), side.class());
        let rail_class = TIMELINE_RAIL.default_classes();
        let mut dot_class = TIMELINE_DOT.default_classes().to_string();
        if let Some(color) = &self.color {
            dot_class.push(' ');
            dot_class.push_str(color.get(ctx).class());
        }
        if self.dot.is_some() {
            dot_class.push_str(" kxed-timeline-dot-custom");
        }
        let content_class = TIMELINE_CONTENT.default_classes();
        let title = self.title.as_ref().map(|t| t.get(ctx));
        view! {
            <li class={&item_class}>
                {Lazy::new(|s| self.render_label(ctx, s))}
                <div class={rail_class} aria-hidden="true">
                    <span class={&dot_class}>
                        {Lazy::new(|s| {
                            if let Some(icon) = &self.dot {
                                icon.render(ctx, s);
                            }
                        })}
                    </span>
                </div>
                <div class={content_class}>
                    @if let Some(title) = &title {
                        <span class="kxed-timeline-title">{title.as_str()}</span>
                    }
                    {Lazy::new(|s| self.content.render(ctx, s))}
                </div>
            </li>
        }
        .render_to(sink);
    }

    fn render_label(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let label_class = TIMELINE_LABEL.default_classes();
        let datetime = self
            .datetime
            .as_ref()
            .map(|value| value.get(ctx))
            .filter(|value| !value.is_empty());
        match (datetime, self.viewer_time_zone) {
            (Some(datetime), true) => {
                view! {
                    <div class={label_class}>
                        {TimeDisplay::iso(datetime.clone())}
                    </div>
                }
                .render_to(sink);
            }
            (Some(datetime), false) => {
                let Some(text) = self.time.as_ref().map(|t| t.get(ctx)) else {
                    return;
                };
                view! {
                    <div class={label_class}>
                        <time datetime={&datetime}>{&text}</time>
                    </div>
                }
                .render_to(sink);
            }
            (None, _) => {
                let Some(text) = self.time.as_ref().map(|t| t.get(ctx)) else {
                    return;
                };
                view! {
                    <div class={label_class}>
                        <time>{&text}</time>
                    </div>
                }
                .render_to(sink);
            }
        }
    }
}
