//! 图表卡片：以 Apache ECharts 6.1.0 + `JsIsland` 统一驱动全部交互图表（折线、柱状、面积、饼/环、漏斗、二维热力图、桑基、箱线、散点与原始 ECharts 选项），零业务端打包且按需加载同源脚本。

mod advanced_types;
pub(super) mod data_table;
pub mod gauge;
mod number_format;
mod option;
mod render;
#[cfg(test)]
mod tests;
mod types;

pub use advanced_types::{BoxplotGroup, SankeyLink, SankeyNode, ScatterPoint, ScatterSeries};
pub use gauge::{GaugeChart, GaugeIndicator, GaugeSweep};
pub use number_format::ChartNumberFormat;
pub use types::{ChartRenderer, ChartSeries, ChartTheme};

use super::Widget;
use super::chrome::WidgetChrome;
use super::length::css_length;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{Icon, RenderSink};
use serde_json::Value;
use std::collections::BTreeMap;

/// ECharts 浏览器构建版本号，与 `assets/vendor/README.md` 同步。
pub const ECHARTS_VERSION: &str = "6.1.0";

/// 图表种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    Bar,
    Line,
    Area,
    Doughnut,
    Pie,
    Funnel,
    Heatmap,
    Sankey,
    Boxplot,
    Scatter,
    Custom,
}

/// 饼图与环图的扇区标签展示方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliceLabels {
    #[default]
    Hidden,
    Percent,
    Value,
}

impl ChartKind {
    pub fn label(self, ctx: &ClosureCtx<'_>) -> String {
        match self {
            Self::Bar => ctx.sdui("sdui-chart-bar"),
            Self::Line => ctx.sdui("sdui-chart-line"),
            Self::Area => ctx.sdui("sdui-chart-area"),
            Self::Doughnut => ctx.sdui("sdui-chart-doughnut"),
            Self::Pie => ctx.sdui("sdui-chart-pie"),
            Self::Funnel => ctx.sdui("sdui-chart-funnel"),
            Self::Heatmap => ctx.sdui("sdui-chart-heatmap"),
            Self::Sankey => ctx.sdui("sdui-chart-sankey"),
            Self::Boxplot => ctx.sdui("sdui-chart-boxplot"),
            Self::Scatter => ctx.sdui("sdui-chart-scatter"),
            Self::Custom => ctx.sdui("sdui-chart-custom"),
        }
    }

    pub const fn starts_at_baseline(self) -> bool {
        matches!(self, Self::Bar | Self::Area)
    }

    const fn icon(self) -> Icon {
        match self {
            Self::Line | Self::Area => Icon::TrendingUp,
            Self::Bar | Self::Boxplot => Icon::BarChart,
            Self::Doughnut | Self::Pie => Icon::PieChart,
            Self::Funnel => Icon::Filter,
            Self::Heatmap => Icon::Grid,
            Self::Sankey | Self::Scatter | Self::Custom => Icon::Activity,
        }
    }

    pub(crate) const fn slug(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Line => "line",
            Self::Area => "area",
            Self::Doughnut => "doughnut",
            Self::Pie => "pie",
            Self::Funnel => "funnel",
            Self::Heatmap => "heatmap",
            Self::Sankey => "sankey",
            Self::Boxplot => "boxplot",
            Self::Scatter => "scatter",
            Self::Custom => "custom",
        }
    }
}

/// 一张交互式 ECharts 图表卡片，支持结构化构建与原始 `EChartsOption` 逃生舱，并可向 Livecell 回传点击与图例切换事件。
pub struct ChartWidget {
    chrome: WidgetChrome,
    pub(crate) id: Option<String>,
    pub(crate) kind: ChartKind,
    pub(crate) series: Vec<ChartSeries>,
    pub(crate) labels: Vec<String>,
    pub(crate) sankey_nodes: Vec<SankeyNode>,
    pub(crate) sankey_links: Vec<SankeyLink>,
    pub(crate) boxplot_groups: Vec<BoxplotGroup>,
    pub(crate) scatter_series: Vec<ScatterSeries>,
    pub(crate) raw_option: Option<Value>,
    pub(crate) option_patch: Option<Value>,
    pub(crate) x_axis_label: Option<String>,
    pub(crate) y_axis_label: Option<String>,
    pub(crate) inverse_y: bool,
    pub(crate) intensity_color: bool,
    pub(crate) height: Option<String>,
    pub(crate) min_height: Option<String>,
    pub(crate) renderer: ChartRenderer,
    pub(crate) theme: ChartTheme,
    pub(crate) on_click: Option<String>,
    pub(crate) on_legend_change: Option<String>,
    pub(crate) empty_message: Closure<String>,
    pub(crate) legend: bool,
    pub(crate) slice_labels: SliceLabels,
    number_format: Option<ChartNumberFormat>,
    axis_number_formats: BTreeMap<usize, ChartNumberFormat>,
}

impl ChartWidget {
    pub fn make(kind: ChartKind) -> Self {
        Self {
            chrome: WidgetChrome::new().default_icon(kind.icon()),
            id: None,
            kind,
            series: Vec::new(),
            labels: Vec::new(),
            sankey_nodes: Vec::new(),
            sankey_links: Vec::new(),
            boxplot_groups: Vec::new(),
            scatter_series: Vec::new(),
            raw_option: None,
            option_patch: None,
            x_axis_label: None,
            y_axis_label: None,
            inverse_y: false,
            intensity_color: false,
            height: None,
            min_height: None,
            renderer: ChartRenderer::Canvas,
            theme: ChartTheme::Auto,
            on_click: None,
            on_legend_change: None,
            empty_message: crate::sdui::i18n::msg("sdui-no-data"),
            legend: true,
            slice_labels: SliceLabels::Hidden,
            number_format: None,
            axis_number_formats: BTreeMap::new(),
        }
    }

    pub fn pie() -> Self {
        Self::make(ChartKind::Pie)
    }

    pub fn funnel() -> Self {
        Self::make(ChartKind::Funnel)
    }

    pub fn heatmap() -> Self {
        Self::make(ChartKind::Heatmap)
    }

    pub fn sankey() -> Self {
        Self::make(ChartKind::Sankey)
    }

    pub fn boxplot() -> Self {
        Self::make(ChartKind::Boxplot)
    }

    pub fn scatter() -> Self {
        Self::make(ChartKind::Scatter)
    }

    /// 原始 ECharts JSON 选项逃生舱，适合雷达、K 线、双 Y 轴或自定义复合图表。
    pub fn echarts(option: Value) -> Self {
        let mut chart = Self::make(ChartKind::Custom);
        chart.raw_option = Some(option);
        chart
    }

    /// 显式指定稳定岛屿 ID；未指定时按图表结构元数据自动生成稳定 ID 以在 morph 时保活 ECharts 实例。
    pub fn id(mut self, id: impl Into<String>) -> Self {
        let value = id.into();
        self.id = (!value.is_empty()).then_some(value);
        self
    }

    pub fn slice_labels(mut self, labels: SliceLabels) -> Self {
        self.slice_labels = labels;
        self
    }

    pub fn series(mut self, series: ChartSeries) -> Self {
        self.series.push(series);
        self
    }

    pub fn all_series(mut self, series: impl IntoIterator<Item = ChartSeries>) -> Self {
        self.series.extend(series);
        self
    }

    pub fn labels<L: Into<String>>(mut self, labels: impl IntoIterator<Item = L>) -> Self {
        self.labels = labels.into_iter().map(Into::into).collect();
        self
    }

    pub fn sankey_nodes(mut self, nodes: impl IntoIterator<Item = SankeyNode>) -> Self {
        self.sankey_nodes.extend(nodes);
        self
    }

    pub fn sankey_links(mut self, links: impl IntoIterator<Item = SankeyLink>) -> Self {
        self.sankey_links.extend(links);
        self
    }

    pub fn boxplot_group(mut self, group: BoxplotGroup) -> Self {
        self.boxplot_groups.push(group);
        self
    }

    pub fn boxplot_groups(mut self, groups: impl IntoIterator<Item = BoxplotGroup>) -> Self {
        self.boxplot_groups.extend(groups);
        self
    }

    pub fn scatter_series(mut self, series: ScatterSeries) -> Self {
        self.scatter_series.push(series);
        self
    }

    pub fn all_scatter_series(mut self, series: impl IntoIterator<Item = ScatterSeries>) -> Self {
        self.scatter_series.extend(series);
        self
    }

    pub fn x_axis_label(mut self, label: impl Into<String>) -> Self {
        let text = label.into();
        self.x_axis_label = (!text.is_empty()).then_some(text);
        self
    }

    pub fn y_axis_label(mut self, label: impl Into<String>) -> Self {
        let text = label.into();
        self.y_axis_label = (!text.is_empty()).then_some(text);
        self
    }

    value_builders! {
        inverse_y() => inverse_y = true;
        intensity_color() => intensity_color = true;
        option_patch(patch: Value) => option_patch = Some(patch);
        /// 数值格式，作用于数值轴刻度、悬停提示、数据标签与图下数据表；缺省显示原始数值。
        number_format(format: ChartNumberFormat) => number_format = Some(format);
    }

    /// 原始选项里有多条数值轴时，单独指定第 `axis` 条（从 0 起）的格式，画在这条轴上的序列跟着用。
    pub fn axis_number_format(mut self, axis: usize, format: ChartNumberFormat) -> Self {
        self.axis_number_formats.insert(axis, format);
        self
    }

    pub fn height(mut self, height: impl Into<String>) -> Self {
        let value = height.into();
        self.height = css_length(&value).map(str::to_string);
        self
    }

    pub fn min_height(mut self, min_height: impl Into<String>) -> Self {
        let value = min_height.into();
        self.min_height = css_length(&value).map(str::to_string);
        self
    }

    pub fn renderer(mut self, renderer: ChartRenderer) -> Self {
        self.renderer = renderer;
        self
    }

    pub fn theme(mut self, theme: ChartTheme) -> Self {
        self.theme = theme;
        self
    }

    pub fn on_click(mut self, action: impl Into<String>) -> Self {
        let value = action.into();
        self.on_click = (!value.is_empty()).then_some(value);
        self
    }

    pub fn on_legend_change(mut self, action: impl Into<String>) -> Self {
        let value = action.into();
        self.on_legend_change = (!value.is_empty()).then_some(value);
        self
    }

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_message = message.into_closure();
        self
    }

    pub fn without_legend(mut self) -> Self {
        self.legend = false;
        self
    }

    pub fn kind(&self) -> ChartKind {
        self.kind
    }

    /// 导出本图表生成的标准 ECharts JSON 选项；空数据时返回 `None`。
    pub fn to_echarts_option(&self) -> Option<Value> {
        option::build(self, &ClosureCtx::empty()).map(|built| built.option)
    }
}

impl Widget for ChartWidget {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        render::render(self, ctx, sink);
    }
}

crate::sdui::widget_chrome_builders!(ChartWidget);
