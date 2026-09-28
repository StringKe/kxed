//! 统计卡片：一组 label/value 数字块，可选前后缀、精度、趋势、描述、图标、语义色、
//! sparkline、加载态与倒计时。数值由调用方算好后传进来，卡片自己不取数、不轮询。

use super::chrome::WidgetChrome;
use super::color::color_variable;
use super::countdown::Countdown;
use super::sparkline::sparkline;
use super::stat_value::{NumberFormat, StatTrend, StatValue};
use super::{display_style, Widget};
use crate::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure};
use crate::{Html, HtmlDiv, HtmlSpan, ToHtml};

/// 一块统计数字。`chart` 是已经算好的 sparkline 取值，非有限点在绘制时被跳过。
pub struct Stat {
    label: Closure<String>,
    value: StatValue,
    format: NumberFormat,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    description: Option<Closure<String>>,
    icon: Option<Closure<Html>>,
    color: Option<Closure<Color>>,
    trend: Option<Closure<StatTrend>>,
    trend_inverse: bool,
    trend_label: Option<Closure<String>>,
    loading: Closure<bool>,
    loading_label: Closure<String>,
    chart: Vec<f64>,
}

impl Stat {
    pub fn make(label: impl IntoClosure<String>, value: impl IntoClosure<String>) -> Self {
        Self::with_value(label, StatValue::text(value))
    }

    /// 数字取值，按 `precision` 与千分位规则在服务端写成文本。
    pub fn number(label: impl IntoClosure<String>, value: f64) -> Self {
        Self::with_value(label, StatValue::Number(value))
    }

    /// 倒计时。服务端只给截止时刻（Unix 毫秒），剩余时间由浏览器逐秒计算，格式见 `countdown_format`。
    pub fn countdown(label: impl IntoClosure<String>, deadline_unix_ms: i64) -> Self {
        Self::with_value(
            label,
            StatValue::Countdown(Countdown {
                deadline_ms: deadline_unix_ms,
                format: "HH:mm:ss".to_string(),
                finish_action: None,
            }),
        )
    }

    fn with_value(label: impl IntoClosure<String>, value: StatValue) -> Self {
        Self {
            label: label.into_closure(),
            value,
            format: NumberFormat::default(),
            prefix: None,
            suffix: None,
            description: None,
            icon: None,
            color: None,
            trend: None,
            trend_inverse: false,
            trend_label: None,
            loading: Closure::value(false),
            loading_label: Closure::value("Loading".to_string()),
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

    /// 语义色。只收 `Color`，任意字符串不进 inline style。显式颜色优先于趋势色。
    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = Some(color.into_closure());
        self
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }

    /// 数字取值保留的小数位数，四舍五入。缺省按取值本身的最短表示。
    pub fn precision(mut self, precision: u8) -> Self {
        self.format.precision = Some(precision);
        self
    }

    /// 千分位分隔符，空串表示不分组。
    pub fn group_separator(mut self, separator: impl Into<String>) -> Self {
        self.format.group_separator = separator.into();
        self
    }

    pub fn decimal_separator(mut self, separator: impl Into<String>) -> Self {
        self.format.decimal_separator = separator.into();
        self
    }

    /// 趋势方向。没有显式 `color` 时上升取成功色、下降取危险色。
    pub fn trend(mut self, trend: impl IntoClosure<StatTrend>) -> Self {
        self.trend = Some(trend.into_closure());
        self
    }

    /// 反向指标：下降是好事，趋势色随之对调。
    pub fn trend_inverse(mut self) -> Self {
        self.trend_inverse = true;
        self
    }

    /// 趋势方向的朗读文字，缺省是 `Up`、`Down` 或 `No change`。
    pub fn trend_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.trend_label = Some(label.into_closure());
        self
    }

    /// 加载中：数值换成占位骨架，数字块带 `aria-busy`。
    pub fn loading(mut self, loading: impl IntoClosure<bool>) -> Self {
        self.loading = loading.into_closure();
        self
    }

    pub fn loading_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.loading_label = label.into_closure();
        self
    }

    /// 倒计时的显示格式：`D` 天、`HH` 时、`mm` 分、`ss` 秒。对非倒计时取值无效。
    pub fn countdown_format(mut self, format: impl Into<String>) -> Self {
        if let StatValue::Countdown(countdown) = &mut self.value {
            countdown.format = format.into();
        }
        self
    }

    /// 倒计时归零时浏览器发出的 action，由组件的 `event` 处理。页面打开时已经过期不会触发。
    pub fn countdown_finish(mut self, action: impl Into<String>) -> Self {
        if let StatValue::Countdown(countdown) = &mut self.value {
            countdown.finish_action = Some(action.into());
        }
        self
    }

    pub fn chart(mut self, points: impl IntoIterator<Item = f64>) -> Self {
        self.chart = points.into_iter().collect();
        self
    }

    pub fn render(&self, context: &ClosureCtx<'_>) -> Html {
        let loading = self.loading.get(context);
        let trend = self.trend.as_ref().map(|trend| trend.get(context));
        let color = match (&self.color, trend) {
            (Some(color), _) => Some(color.get(context)),
            (None, Some(trend)) => Some(trend.color(self.trend_inverse)),
            (None, None) => None,
        };
        let mut stat = HtmlDiv::new().class(ElementKind::STAT.default_classes());
        if let Some(color) = color {
            // 颜色写在卡片上，数字与 sparkline 走 currentcolor 继承，标签与描述在 CSS 里已固定为 muted。
            stat = stat.attr("style", format!("color:{}", color_variable(color)));
        }
        if loading {
            stat = stat.aria("busy", "true");
        }
        stat = stat.child(
            HtmlSpan::new()
                .class(ElementKind::STAT_LABEL.default_classes())
                .child(Html::text(&self.label.get(context))),
        );
        stat = stat.child(if loading {
            self.skeleton(context)
        } else {
            self.value_row(context, trend)
        });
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
        if let Some(chart) = sparkline(&self.chart).filter(|_| !loading) {
            stat = stat.child(chart);
        }
        stat.to_html()
    }

    /// 只有数值本身时保持单个 `.kxed-stat-value`，前后缀与趋势出现时才包一层横排容器。
    fn value_row(&self, context: &ClosureCtx<'_>, trend: Option<StatTrend>) -> Html {
        let class = ElementKind::STAT_VALUE.default_classes();
        let value = match &self.value {
            StatValue::Text(text) => HtmlSpan::new()
                .class(class)
                .child(Html::text(&text.get(context)))
                .to_html(),
            StatValue::Number(number) => HtmlSpan::new()
                .class(class)
                .child(Html::text(&self.format.format(*number)))
                .to_html(),
            StatValue::Countdown(countdown) => countdown.render(class).style(display_style()),
        };
        if self.prefix.is_none() && self.suffix.is_none() && trend.is_none() {
            return value;
        }
        let mut row = HtmlDiv::new().class("kxed-stat-value-row");
        if let Some(trend) = trend {
            let label = match &self.trend_label {
                Some(label) => label.get(context),
                None => trend.default_label().to_string(),
            };
            row = row.child(
                HtmlSpan::new()
                    .class("kxed-stat-trend")
                    .class(trend.class())
                    .child(
                        HtmlSpan::new()
                            .class("kxed-sr-only")
                            .child(Html::text(&label)),
                    ),
            );
        }
        if let Some(prefix) = &self.prefix {
            row = row.child(
                HtmlSpan::new()
                    .class("kxed-stat-prefix")
                    .child(Html::text(&prefix.get(context))),
            );
        }
        row = row.child(value);
        if let Some(suffix) = &self.suffix {
            row = row.child(
                HtmlSpan::new()
                    .class("kxed-stat-suffix")
                    .child(Html::text(&suffix.get(context))),
            );
        }
        row.to_html().style(display_style())
    }

    fn skeleton(&self, context: &ClosureCtx<'_>) -> Html {
        HtmlSpan::new()
            .class(ElementKind::STAT_VALUE.default_classes())
            .class("kxed-stat-skeleton")
            .child(
                HtmlSpan::new()
                    .class("kxed-sr-only")
                    .child(Html::text(&self.loading_label.get(context))),
            )
            .to_html()
            .style(display_style())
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
