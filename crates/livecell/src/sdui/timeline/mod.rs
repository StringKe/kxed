//! Timeline：按时间顺序排列的一组事件。它是有序列表 `<ol>`，每项带可选时间标签、语义色圆点或自定义图标，以及一条表示「仍在进行」的 pending 项；数据由调用方在 mount 或 event 里取好后逐项交进来，render 保持同步。

mod item;
#[cfg(test)]
mod tests;

pub use item::{TimelineItem, TimelineSide};

use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
    SchemaComponent, SchemaNode, Size,
};
use crate::sdui::{push_assets, push_style, Assets, RenderSink};

pub const TIMELINE: ElementKind = ElementKind::new("kxed-timeline");
pub const TIMELINE_ITEM: ElementKind = ElementKind::new("kxed-timeline-item");
pub const TIMELINE_RAIL: ElementKind = ElementKind::new("kxed-timeline-rail");
pub const TIMELINE_DOT: ElementKind = ElementKind::new("kxed-timeline-dot");
pub const TIMELINE_LABEL: ElementKind = ElementKind::new("kxed-timeline-label");
pub const TIMELINE_CONTENT: ElementKind = ElementKind::new("kxed-timeline-content");
pub const TIMELINE_PENDING: ElementKind = ElementKind::new("kxed-timeline-pending");

/// 内容相对时间轴的排布。`Alternate` 按序号左右交替，单项可用 `TimelineItem::side` 固定。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimelineMode {
    #[default]
    Left,
    Right,
    Alternate,
}

impl TimelineMode {
    const fn class(self) -> &'static str {
        match self {
            Self::Left => "kxed-timeline-left",
            Self::Right => "kxed-timeline-right",
            Self::Alternate => "kxed-timeline-alternate",
        }
    }
}

pub struct Timeline {
    items: Vec<TimelineItem>,
    mode: TimelineMode,
    reverse: bool,
    label: Option<Closure<String>>,
    pending: Option<Closure<String>>,
    pending_dot: Option<SchemaNode>,
    size: Closure<Size>,
    assets: Assets,
}

impl Timeline {
    pub fn make() -> Self {
        Self {
            items: Vec::new(),
            mode: TimelineMode::Left,
            reverse: false,
            label: None,
            pending: None,
            pending_dot: None,
            size: Closure::value(Size::Md),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn item(mut self, item: TimelineItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = TimelineItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn mode(mut self, mode: TimelineMode) -> Self {
        self.mode = mode;
        self
    }

    /// 倒序展示，pending 项随之移到最前。
    pub fn reverse(mut self) -> Self {
        self.reverse = true;
        self
    }

    /// 列表的可访问名称。同页有多条时间线时用它区分。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    /// 末尾追加一项「进行中」，文字说明还在发生什么。
    pub fn pending(mut self, text: impl IntoClosure<String>) -> Self {
        self.pending = Some(text.into_closure());
        self
    }

    /// pending 项的圆点内容，缺省是 CSS 画的旋转环。
    pub fn pending_dot(mut self, dot: impl SchemaComponent) -> Self {
        self.pending_dot = Some(SchemaNode::component(dot));
        self
    }

    /// 圆点边长、字号与条目间距的档位，xs 与 sm 同档；内容里的控件不跟着变档。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let visible: Vec<(usize, &TimelineItem)> = self
            .items
            .iter()
            .filter(|item| item.is_visible(ctx))
            .enumerate()
            .collect();
        let pending_index = visible.len();

        sink.buf.push_static("<ol class=\"");
        sink.buf.push_attr_escaped(TIMELINE.default_classes());
        sink.buf.push_static(" ");
        sink.buf.push_static(self.mode.class());
        sink.buf.push_static("\"");
        if let Some(size) = self.size.get(ctx).data_value() {
            sink.buf.push_static(" data-");
            sink.buf.push_static(Size::DATA);
            sink.buf.push_static("=\"");
            sink.buf.push_attr_escaped(size);
            sink.buf.push_static("\"");
        }
        if let Some(label) = &self.label {
            sink.buf.push_static(" aria-label=\"");
            sink.buf.push_attr_escaped(&label.get(ctx));
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(">");
        if self.reverse {
            self.render_pending_item(ctx, pending_index, sink);
            for &(index, item) in visible.iter().rev() {
                item.render(ctx, self.side(item, index), sink);
            }
        } else {
            for &(index, item) in &visible {
                item.render(ctx, self.side(item, index), sink);
            }
            self.render_pending_item(ctx, pending_index, sink);
        }
        sink.buf.push_static("</ol>");
        push_style(sink, timeline_style());
        push_assets(sink, &self.assets);
    }

    fn side(&self, item: &TimelineItem, index: usize) -> TimelineSide {
        match self.mode {
            TimelineMode::Left => TimelineSide::End,
            TimelineMode::Right => TimelineSide::Start,
            TimelineMode::Alternate => item.fixed_side().unwrap_or(if index.is_multiple_of(2) {
                TimelineSide::End
            } else {
                TimelineSide::Start
            }),
        }
    }

    /// pending 是状态说明而不是一条已发生的事件：它带 `role="status"`，页面更新时读屏软件会播报新的进行中文字。
    fn render_pending_item(&self, ctx: &ClosureCtx<'_>, index: usize, sink: &mut RenderSink<'_>) {
        let Some(pending) = &self.pending else {
            return;
        };
        let text = pending.get(ctx);
        let side = match self.mode {
            TimelineMode::Right => TimelineSide::Start,
            TimelineMode::Alternate if index % 2 == 1 => TimelineSide::Start,
            _ => TimelineSide::End,
        };
        sink.buf.push_static("<li class=\"");
        sink.buf
            .push_attr_escaped(TIMELINE_ITEM.default_classes());
        sink.buf.push_static(" ");
        sink.buf
            .push_attr_escaped(TIMELINE_PENDING.default_classes());
        sink.buf.push_static(" ");
        sink.buf.push_static(side.class());
        sink.buf.push_static("\" aria-busy=\"true\"><div class=\"");
        sink.buf
            .push_attr_escaped(TIMELINE_RAIL.default_classes());
        sink.buf.push_static("\" aria-hidden=\"true\"><span class=\"");
        sink.buf.push_attr_escaped(TIMELINE_DOT.default_classes());
        if self.pending_dot.is_none() {
            sink.buf.push_static(" kxed-timeline-spinner");
        }
        sink.buf.push_static("\">");
        if let Some(dot) = &self.pending_dot {
            dot.render(ctx, sink);
        }
        sink.buf.push_static("</span></div><div class=\"");
        sink.buf
            .push_attr_escaped(TIMELINE_CONTENT.default_classes());
        sink.buf.push_static("\" role=\"status\">");
        sink.buf.push_escaped(&text);
        sink.buf.push_static("</div></li>");
    }
}

impl Default for Timeline {
    fn default() -> Self {
        Self::make()
    }
}

crate::sdui::schema::impl_schema_render!(Timeline);

pub(crate) fn timeline_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/timeline.css")
}
