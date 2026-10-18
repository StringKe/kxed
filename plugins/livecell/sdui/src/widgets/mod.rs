//! Widget 仪表盘卡片：统计概览与服务端渲染的 inline SVG 图表。widget 不取数、不轮询、
//! 不发事件，`render_schema` 是同步的，数据由调用方在 mount 或 event 里取好后传进来，
//! 刷新走既有的 realtime 推送或用户动作。

mod chart;
mod chrome;
mod color;
mod container;
mod countdown;
mod geometry;
mod inline;
mod length;
mod sparkline;
mod spoiler;
mod stat;
mod stat_value;
mod stat_widget;
mod status;
mod svg;
#[cfg(test)]
mod tests;

pub use chart::{
    ChartKind, ChartSeries, ChartWidget, GaugeChart, GaugeIndicator, GaugeSweep, SliceLabels,
};
pub use chrome::{widget_chrome_builders, WidgetChrome};
pub use container::Widgets;
pub use countdown::{format_remaining, iso_utc};
pub use geometry::{Bounds, Plot};
pub use inline::{highlight, Highlight, Kbd};
pub use length::css_length;
pub use spoiler::Spoiler;
pub use stat::Stat;
pub use stat_value::StatTrend;
pub use stat_widget::StatWidget;
pub use svg::{svg_number, tick_label};

/// 统计块扩展形态与行内小组件的样式表。只有用到这些形态时才随 `Html` 上浮，
/// 普通统计卡片的资产集合不变。
pub(crate) fn display_style() -> crate::Style {
    crate::style!(file: "assets/display.css")
}

use crate::schema::{ClosureCtx, SchemaComponent};
use crate::Html;

/// 一块仪表盘卡片的合同：交出外壳供容器统一组装，再按上下文渲染卡片内容。
/// 合同 dyn 安全，`Widgets` 持有 `Box<dyn Widget>`，第三方 widget 与内置 widget 混排。
pub trait Widget: Send + Sync + 'static {
    fn chrome(&self) -> &WidgetChrome;

    fn body(&self, context: &ClosureCtx<'_>) -> Html;
}

/// 按外壳渲染一块卡片。不可见时不产出任何节点，morph 因此直接把卡片从栅格里摘掉。
pub fn render_widget(widget: &dyn Widget, context: &ClosureCtx<'_>) -> Html {
    let chrome = widget.chrome();
    if !chrome.is_visible(context) {
        return Html::default();
    }
    let body = if chrome.is_ready(context) {
        widget.body(context)
    } else {
        Html::default()
    };
    chrome.card(context, body)
}

macro_rules! schema_widget {
    ($($widget:ty),+ $(,)?) => {$(
        impl SchemaComponent for $widget {
            fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
                render_widget(self, context)
            }
        }
    )+};
}

schema_widget!(ChartWidget, StatWidget);
