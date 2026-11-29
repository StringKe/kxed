//! 图表 widget。所有图形都在服务端算好坐标写成 inline SVG，浏览器不参与绘制：页面只有一套 browser runtime，引入 JS 图表库会带来第二套 bundle，而 morph 能直接替换整段 SVG，服务端主动推送比客户端轮询更准。

mod funnel;
mod gauge;
mod heatmap;
mod render;
mod shapes;
mod slices;
#[cfg(test)]
mod tests;

pub use gauge::{GaugeChart, GaugeIndicator, GaugeSweep};

use super::chrome::WidgetChrome;
use super::color::{color_variable, custom_color};
use super::Widget;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure};
use crate::sdui::Html;

/// 图形种类。Bar 画 `<rect>`，Line 画 `<polyline>`，Area 画闭合填充 `<path>`，Doughnut 与 Pie 画圆弧，Funnel 画居中梯形转化漏斗，Heatmap 画二维强度色阶网格。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    Bar,
    Line,
    Area,
    Doughnut,
    Pie,
    Funnel,
    Heatmap,
}

/// 扇区标签。Doughnut 与 Pie 在扇区外侧写占比或原值，其他图形忽略它。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SliceLabels {
    #[default]
    Hidden,
    Percent,
    Value,
}

impl ChartKind {
    /// 无障碍标签用的图形名。SVG 是一张图，读屏需要一句话说明它画了什么。
    pub fn label(self, ctx: &ClosureCtx<'_>) -> String {
        match self {
            Self::Bar => ctx.sdui("sdui-chart-bar"),
            Self::Line => ctx.sdui("sdui-chart-line"),
            Self::Area => ctx.sdui("sdui-chart-area"),
            Self::Doughnut => ctx.sdui("sdui-chart-doughnut"),
            Self::Pie => ctx.sdui("sdui-chart-pie"),
            Self::Funnel => {
                localized_kind_label(ctx, "sdui-chart-funnel", "Funnel chart", "漏斗图")
            }
            Self::Heatmap => localized_kind_label(ctx, "sdui-chart-heatmap", "Heatmap", "热力图"),
        }
    }

    /// 是否从基线画起。柱与面积必须把 0 纳入取值范围，折线与其他图形不需要。
    pub const fn starts_at_baseline(self) -> bool {
        matches!(self, Self::Bar | Self::Area)
    }
}

fn localized_kind_label(ctx: &ClosureCtx<'_>, key: &str, en: &str, zh: &str) -> String {
    if crate::sdui::i18n::builtin().defines(key) {
        return ctx.sdui(key);
    }
    if ctx.locale().as_str().starts_with("zh") {
        zh.to_string()
    } else {
        en.to_string()
    }
}

/// 一条数据序列。取值由调用方算好，非有限取值在绘制时被跳过而不是画成 NaN 坐标。
pub struct ChartSeries {
    label: String,
    points: Vec<f64>,
    color: Option<String>,
}

impl ChartSeries {
    pub fn new(label: impl Into<String>, points: impl IntoIterator<Item = f64>) -> Self {
        Self {
            label: label.into(),
            points: points.into_iter().collect(),
            color: None,
        }
    }

    /// 语义色，映射到主题变量。
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color_variable(color).to_string());
        self
    }

    /// 自定义颜色，只放行 `css_color` 白名单内的值；被拒时退回按序号取色。
    pub fn css_color(mut self, color: &str) -> Self {
        self.color = custom_color(color);
        self
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn points(&self) -> &[f64] {
        &self.points
    }

    pub fn color_value(&self) -> Option<&str> {
        self.color.as_deref()
    }

    /// 扇区大小。扇区没有负角度，负数与非有限取值都不参与求和。
    pub fn total(&self) -> f64 {
        self.points
            .iter()
            .filter(|value| value.is_finite() && **value > 0.0)
            .sum()
    }
}

/// 一张图表卡片。序列、x 轴标签与空态说明都由调用方给定，卡片不取数、不发事件。
pub struct ChartWidget {
    chrome: WidgetChrome,
    kind: ChartKind,
    series: Vec<ChartSeries>,
    labels: Vec<String>,
    empty_message: Closure<String>,
    legend: bool,
    slice_labels: SliceLabels,
}

impl ChartWidget {
    pub fn make(kind: ChartKind) -> Self {
        Self {
            chrome: WidgetChrome::new(),
            kind,
            series: Vec::new(),
            labels: Vec::new(),
            empty_message: crate::sdui::i18n::msg("sdui-no-data"),
            legend: true,
            slice_labels: SliceLabels::Hidden,
        }
    }

    /// 实心饼图，每条序列一片。
    pub fn pie() -> Self {
        Self::make(ChartKind::Pie)
    }

    /// 漏斗图，支持多条序列（每条一阶段）或单条序列配合 `labels`。
    pub fn funnel() -> Self {
        Self::make(ChartKind::Funnel)
    }

    /// 二维网格热力图，每条序列代表一行，`labels` 代表列标签。
    pub fn heatmap() -> Self {
        Self::make(ChartKind::Heatmap)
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

    /// x 轴刻度标签。数量与序列取值个数无关，缺失的刻度不画文字。
    pub fn labels<L>(mut self, labels: impl IntoIterator<Item = L>) -> Self
    where
        L: Into<String>,
    {
        self.labels = labels.into_iter().map(Into::into).collect();
        self
    }

    /// 没有任何可画取值时显示的说明。空数据渲染成一句话，而不是一张空 SVG。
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

    pub fn render(&self) -> Html {
        super::render_widget(self, &ClosureCtx::empty())
    }
}

impl Widget for ChartWidget {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        render::render(self, ctx)
    }
}

crate::sdui::widget_chrome_builders!(ChartWidget);
