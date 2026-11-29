//! Widget 仪表盘卡片：统计概览、Apache ECharts 交互图表与原生 Canvas 热力图叠加层。widget 不取数、不轮询，数据由调用方在 mount 或 event 里取好后传进来，交互事件通过 `JsIsland` 白名单动作回传服务端。

mod chart;
mod chrome;
mod color;
mod container;
mod countdown;
mod geometry;
mod heatmap_overlay;
mod inline;
mod island;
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
mod utc;

pub use chart::{
    BoxplotGroup, ChartKind, ChartRenderer, ChartSeries, ChartTheme, ChartWidget, GaugeChart,
    GaugeIndicator, GaugeSweep, SankeyLink, SankeyNode, ScatterPoint, ScatterSeries, SliceLabels,
    ECHARTS_VERSION,
};
pub use chrome::{widget_chrome_builders, WidgetChrome};
pub use container::Widgets;
pub use countdown::format_remaining;
pub use geometry::{Bounds, Plot};
pub use heatmap_overlay::{
    HeatmapBackdrop, HeatmapOverlay, HeatmapOverlayMode, HeatmapPalette, HeatmapPoint, ReachSegment,
};
pub use inline::{highlight, Highlight, Kbd};
pub use island::JsIsland;
pub use length::css_length;
pub use spoiler::Spoiler;
pub use stat::Stat;
pub use stat_value::{StatNumber, StatTrend};
pub use stat_widget::StatWidget;
pub use status::WidgetStatus;
pub use svg::{svg_number, tick_label};
pub use utc::iso_utc;

/// 统计块扩展形态与行内小组件的样式表。只有用到这些形态时才随 `Html` 上浮，普通统计卡片的资产集合不变。
pub(crate) fn display_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/display.css")
}

/// 卡片外壳与嵌套指标块的样式，随每块卡片与每个 `Stat` 上浮。
pub(crate) fn chrome_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/widget-chrome.css")
}

use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::Html;

/// 一块仪表盘卡片的合同：交出外壳供容器统一组装，再按上下文渲染卡片内容。合同 dyn 安全，`Widgets` 持有 `Box<dyn Widget>`，第三方 widget 与内置 widget 混排。
pub trait Widget: Send + Sync + 'static {
    fn chrome(&self) -> &WidgetChrome;

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html;

    /// 外壳之外裁决的数据状态。缺省 `None` 读外壳自己的声明；包装 widget 的宿主页面按自己取数的结果返回 `Some`，被包装的 widget 不必知道状态从哪来。
    fn status(&self, _ctx: &ClosureCtx<'_>) -> Option<WidgetStatus> {
        None
    }

    /// 加载中与最终布局同形的占位。缺省 `None` 由外壳画段落骨架；包装 widget 的宿主转交被包装者的结果。
    fn skeleton(&self, _ctx: &ClosureCtx<'_>) -> Option<Html> {
        None
    }
}

/// 按外壳渲染一块卡片。不可见时不产出任何节点，morph 因此直接把卡片从栅格里摘掉。
pub fn render_widget(widget: &dyn Widget, ctx: &ClosureCtx<'_>) -> Html {
    let chrome = widget.chrome();
    if !chrome.is_visible(ctx) {
        return Html::default();
    }
    let status = widget.status(ctx).unwrap_or_else(|| chrome.status(ctx));
    let body = match status.state {
        crate::sdui::ViewState::Ready => widget.body(ctx),
        crate::sdui::ViewState::Loading => match widget.skeleton(ctx) {
            Some(skeleton) => return chrome.card_loading(ctx, skeleton, status),
            None => Html::default(),
        },
        _ => Html::default(),
    };
    chrome.card_with(ctx, body, status)
}

macro_rules! schema_widget {
    ($($widget:ty),+ $(,)?) => {$(
        impl SchemaComponent for $widget {
            fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
                render_widget(self, ctx)
            }
        }
    )+};
}

schema_widget!(ChartWidget, JsIsland, StatWidget);
