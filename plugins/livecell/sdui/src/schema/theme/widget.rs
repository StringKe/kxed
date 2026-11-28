//! Widget 仪表盘槽位：卡片 grid、统计数字与服务端算好坐标的 inline SVG 图表。

use super::kind::ElementKind;

impl ElementKind {
    pub const WIDGETS: Self = Self::new("kxed-widgets");
    pub const WIDGET: Self = Self::new("kxed-widget");
    pub const WIDGET_HEADER: Self = Self::new("kxed-widget-header");
    pub const WIDGET_HEADING: Self = Self::new("kxed-widget-heading");
    pub const WIDGET_DESCRIPTION: Self = Self::new("kxed-widget-description");
    pub const WIDGET_BODY: Self = Self::new("kxed-widget-body");
    pub const WIDGET_FOOTER: Self = Self::new("kxed-widget-footer");
    pub const STAT_GRID: Self = Self::new("kxed-stat-grid");
    pub const STAT: Self = Self::new("kxed-stat");
    pub const STAT_LABEL: Self = Self::new("kxed-stat-label");
    pub const STAT_VALUE: Self = Self::new("kxed-stat-value");
    pub const STAT_DESCRIPTION: Self = Self::new("kxed-stat-description");
    pub const STAT_ICON: Self = Self::new("kxed-stat-icon");
    pub const STAT_CHART: Self = Self::new("kxed-stat-chart");
    pub const CHART: Self = Self::new("kxed-chart");
    pub const CHART_SVG: Self = Self::new("kxed-chart-svg");
    pub const CHART_LEGEND: Self = Self::new("kxed-chart-legend");
    pub const CHART_LEGEND_ITEM: Self = Self::new("kxed-chart-legend-item");
    pub const CHART_AXIS: Self = Self::new("kxed-chart-axis");
    pub const CHART_SERIES: Self = Self::new("kxed-chart-series");
}
