//! 统计卡片：一组 label/value 数字块，可选描述、图标、语义色与 sparkline。
//! 数值由调用方算好后传进来，卡片自己不取数、不轮询，渲染是纯同步的。

use super::chrome::WidgetChrome;
use super::color::color_variable;
use super::geometry::{Bounds, Plot};
use super::{svg, Widget};
use crate::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure};
use crate::{Html, HtmlDiv, HtmlSpan, ToHtml};

/// sparkline 的 viewBox。CSS 已经固定它的显示高度与 100% 宽度，
/// 这里只需要一个够密的坐标网格，`preserveAspectRatio` 关掉等比后横向铺满卡片。
const SPARK_WIDTH: f64 = 240.0;
const SPARK_HEIGHT: f64 = 48.0;

/// 一块统计数字。`chart` 是已经算好的 sparkline 取值，非有限点在绘制时被跳过。
pub struct Stat {
    label: Closure<String>,
    value: Closure<String>,
    description: Option<Closure<String>>,
    icon: Option<Closure<Html>>,
    color: Option<Closure<Color>>,
    chart: Vec<f64>,
}

impl Stat {
    pub fn make(label: impl IntoClosure<String>, value: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            value: value.into_closure(),
            description: None,
            icon: None,
            color: None,
            chart: Vec::new(),
        }
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 图标由产品提供，schema 层不自带图标集。图标是装饰，标签已经说明了数字含义。
    pub fn icon(mut self, icon: impl IntoClosure<Html>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    /// 语义色。只收 `Color`，任意字符串不进 inline style。
    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = Some(color.into_closure());
        self
    }

    pub fn chart(mut self, points: impl IntoIterator<Item = f64>) -> Self {
        self.chart = points.into_iter().collect();
        self
    }

    pub fn render(&self, context: &ClosureCtx<'_>) -> Html {
        let mut stat = HtmlDiv::new().class(ElementKind::STAT.default_classes());
        if let Some(color) = &self.color {
            // 颜色写在卡片上，数字与 sparkline 走 currentcolor 继承，标签与描述在 CSS 里已固定为 muted。
            stat = stat.attr(
                "style",
                format!("color:{}", color_variable(color.get(context))),
            );
        }
        stat = stat
            .child(
                HtmlSpan::new()
                    .class(ElementKind::STAT_LABEL.default_classes())
                    .child(Html::text(&self.label.get(context))),
            )
            .child(
                HtmlSpan::new()
                    .class(ElementKind::STAT_VALUE.default_classes())
                    .child(Html::text(&self.value.get(context))),
            );
        if let Some(description) = &self.description {
            stat = stat.child(
                HtmlSpan::new()
                    .class(ElementKind::STAT_DESCRIPTION.default_classes())
                    .child(Html::text(&description.get(context))),
            );
        }
        if let Some(icon) = &self.icon {
            stat = stat.child(
                HtmlSpan::new()
                    .class(ElementKind::STAT_ICON.default_classes())
                    .aria("hidden", "true")
                    .child(icon.get(context)),
            );
        }
        if let Some(chart) = self.sparkline() {
            stat = stat.child(chart);
        }
        stat.to_html()
    }

    /// 没有任何有限取值时不产出 SVG，空图形只会在卡片里留一块无解释的空白。
    fn sparkline(&self) -> Option<Html> {
        let bounds = Bounds::of(self.chart.iter().copied())?.padded();
        let plot = Plot::new(SPARK_WIDTH, SPARK_HEIGHT, bounds).with_insets(2.0, 4.0, 2.0, 4.0);
        let points: Vec<(f64, f64)> = self
            .chart
            .iter()
            .enumerate()
            .filter(|(_, value)| value.is_finite())
            .map(|(index, value)| (plot.x(index, self.chart.len()), plot.y(*value)))
            .collect();
        let shape = match points.as_slice() {
            [] => return None,
            [(x, y)] => svg::circle(*x, *y, 2.5).attr("style", "fill:currentcolor"),
            _ => svg::polyline(&points)
                .attr("fill", "none")
                .attr("stroke", "currentcolor")
                .attr("stroke-width", "2")
                .attr("stroke-linecap", "round")
                .attr("stroke-linejoin", "round")
                // viewBox 被横向拉伸，不锁住笔画宽度的话线条会跟着变粗。
                .attr("vector-effect", "non-scaling-stroke"),
        };
        Some(
            svg::root(SPARK_WIDTH, SPARK_HEIGHT, "none")
                .class(ElementKind::STAT_CHART.default_classes())
                .aria("hidden", "true")
                .child(shape)
                .to_html(),
        )
    }
}

/// 统计概览 widget：一张卡片里铺一组统计数字。
pub struct StatWidget {
    chrome: WidgetChrome,
    stats: Vec<Stat>,
}

impl StatWidget {
    pub fn make() -> Self {
        Self {
            chrome: WidgetChrome::new(),
            stats: Vec::new(),
        }
    }

    pub fn stat(mut self, stat: Stat) -> Self {
        self.stats.push(stat);
        self
    }

    pub fn stats(mut self, stats: impl IntoIterator<Item = Stat>) -> Self {
        self.stats.extend(stats);
        self
    }

    pub fn render(&self) -> Html {
        super::render_widget(self, &ClosureCtx::empty())
    }
}

impl Default for StatWidget {
    fn default() -> Self {
        Self::make()
    }
}

impl Widget for StatWidget {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, context: &ClosureCtx<'_>) -> Html {
        HtmlDiv::new()
            .class(ElementKind::STAT_GRID.default_classes())
            .children(self.stats.iter().map(|stat| stat.render(context)))
            .to_html()
    }
}

crate::widget_chrome_builders!(StatWidget);
