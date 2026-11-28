//! Timeline：按时间顺序排列的一组事件。它是有序列表 `<ol>`，每项带可选时间标签、语义色圆点或自定义图标，以及一条表示「仍在进行」的 pending 项；数据由调用方在 mount 或 event 里取好后逐项交进来，render 保持同步。

mod item;
#[cfg(test)]
mod tests;

pub use item::{TimelineItem, TimelineSide};

use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
    SchemaComponent, Size,
};
use crate::sdui::{Assets, Html, HtmlDiv, HtmlLi, HtmlOl, HtmlSpan, ToHtml};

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
    pending_dot: Option<Closure<Html>>,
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
    pub fn pending_dot(mut self, dot: impl IntoClosure<Html>) -> Self {
        self.pending_dot = Some(dot.into_closure());
        self
    }

    /// 圆点边长、字号与条目间距的档位，xs 与 sm 同档；内容里的控件不跟着变档。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut rows: Vec<Html> = self
            .items
            .iter()
            .filter(|item| item.is_visible(ctx))
            .enumerate()
            .map(|(index, item)| item.render(ctx, self.side(item, index)))
            .collect();
        if let Some(pending) = self.pending_item(ctx, rows.len()) {
            rows.push(pending);
        }
        if self.reverse {
            rows.reverse();
        }
        let mut list = HtmlOl::new()
            .class(TIMELINE.default_classes())
            .class(self.mode.class());
        if let Some(size) = self.size.get(ctx).data_value() {
            list = list.data(Size::DATA, size);
        }
        if let Some(label) = &self.label {
            list = list.aria("label", label.get(ctx));
        }
        list.children(rows)
            .to_html()
            .style(timeline_style())
            .with_assets(&self.assets)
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
    fn pending_item(&self, ctx: &ClosureCtx<'_>, index: usize) -> Option<Html> {
        let text = self.pending.as_ref()?.get(ctx);
        let side = match self.mode {
            TimelineMode::Right => TimelineSide::Start,
            TimelineMode::Alternate if index % 2 == 1 => TimelineSide::Start,
            _ => TimelineSide::End,
        };
        let dot = match &self.pending_dot {
            Some(dot) => HtmlSpan::new()
                .class(TIMELINE_DOT.default_classes())
                .child(dot.get(ctx)),
            None => HtmlSpan::new()
                .class(TIMELINE_DOT.default_classes())
                .class("kxed-timeline-spinner"),
        };
        Some(
            HtmlLi::new()
                .class(TIMELINE_ITEM.default_classes())
                .class(TIMELINE_PENDING.default_classes())
                .class(side.class())
                .aria("busy", "true")
                .child(
                    HtmlDiv::new()
                        .class(TIMELINE_RAIL.default_classes())
                        .aria("hidden", "true")
                        .child(dot),
                )
                .child(
                    HtmlDiv::new()
                        .class(TIMELINE_CONTENT.default_classes())
                        .role("status")
                        .child(Html::text(&text)),
                )
                .to_html(),
        )
    }
}

impl Default for Timeline {
    fn default() -> Self {
        Self::make()
    }
}

impl SchemaComponent for Timeline {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}

pub(crate) fn timeline_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/timeline.css")
}
