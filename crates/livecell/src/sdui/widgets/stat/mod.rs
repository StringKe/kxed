//! 指标卡：label/value 数字块，可选前后缀、精度、金额、趋势、描述、图标、语义色、迷你图（折线、面积、柱、进度条）、页脚、下钻地址、加载态与倒计时。数值由调用方算好后传进来，卡片自己不取数、不轮询。

mod parts;

use super::countdown::Countdown;
use super::display_style;
use super::sparkline::{self, Visual};
use super::stat_value::{NumberFormat, StatNumber, StatTrend, StatValue};
use crate::sdui::display::CURRENCY_PRECISION;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure};
use crate::sdui::{push_style, PreEscaped, RenderSink};
use std::time::SystemTime;

/// 一块统计数字。迷你图的取值是已经算好的数，非有限点在绘制时被跳过。
pub struct Stat {
    label: Closure<String>,
    value: StatValue,
    format: NumberFormat,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    description: Option<Closure<String>>,
    icon: Option<Closure<PreEscaped<String>>>,
    color: Option<Closure<Color>>,
    trend: Option<Closure<StatTrend>>,
    trend_inverse: bool,
    trend_label: Option<Closure<String>>,
    loading: Closure<bool>,
    loading_label: Closure<String>,
    visual: Option<Visual>,
    footer: Option<Closure<String>>,
    url: Option<Closure<String>>,
}

impl Stat {
    pub fn make(label: impl IntoClosure<String>, value: impl IntoClosure<String>) -> Self {
        Self::with_value(label, StatValue::text(value))
    }

    /// 数字取值，浮点与整数计数都直接传，按 `precision` 与千分位规则在服务端写成文本。
    pub fn number(label: impl IntoClosure<String>, value: impl Into<StatNumber>) -> Self {
        Self::with_value(label, StatValue::Number(value.into().0))
    }

    /// 倒计时。服务端只给截止时刻，与卡片外壳的 `updated_at` 同为 `SystemTime`；剩余时间由浏览器逐秒计算，格式见 `countdown_format`。
    pub fn countdown(label: impl IntoClosure<String>, deadline: SystemTime) -> Self {
        Self::with_value(
            label,
            StatValue::Countdown(Countdown {
                deadline,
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
            loading_label: crate::sdui::i18n::msg("sdui-loading"),
            visual: None,
            footer: None,
            url: None,
        }
    }

    /// 下钻地址：整块卡片可点，走站内导航。地址过 `is_safe_href` 白名单，被拒时卡片不可点。
    pub fn url(mut self, url: impl IntoClosure<String>) -> Self {
        self.url = Some(url.into_closure());
        self
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 装饰图标，接受内置 `Icon` 或自定义 `PreEscaped<String>`。图标是装饰，标签已经说明了数字含义。
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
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

    /// 金额：与 `NumberColumn::currency`、`NumberEntry::currency` 相同，两位小数，符号写进数值文本、负号在符号前，例如 `Stat::number("Revenue", total).currency("¥")`。只作用于 `Stat::number`。
    pub fn currency(mut self, symbol: impl IntoClosure<String>) -> Self {
        self.format.precision = Some(CURRENCY_PRECISION);
        self.format.currency = Some(symbol.into_closure());
        self
    }

    /// 按页面语言格式化 `Stat::number` 的取值，与 `NumberColumn::viewer_locale` 相同，例如 `Stat::number("Revenue", total).currency("USD").viewer_locale()` 在 zh-CN 页面显示 `US$1,234.50`。
    pub fn viewer_locale(mut self) -> Self {
        self.format.viewer_locale = true;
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

    /// 趋势的对比文字（例如「较上周 +12%」），在数值下方单独一行显示，三角与文字取趋势色，数值保持正文色；不设时趋势只是数值旁的三角，读屏念 `Up`、`Down` 或 `No change`，整块指标取趋势色。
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

    /// 底部折线。
    pub fn chart(mut self, points: impl IntoIterator<Item = f64>) -> Self {
        self.visual = Some(Visual::Line(points.into_iter().collect()));
        self
    }

    /// 底部面积图：折线加下方填充，适合金额这类连续趋势。
    pub fn area(mut self, points: impl IntoIterator<Item = f64>) -> Self {
        self.visual = Some(Visual::Area(points.into_iter().collect()));
        self
    }

    /// 底部迷你柱图：每个取值一根柱，适合按日计数。
    pub fn bars(mut self, values: impl IntoIterator<Item = f64>) -> Self {
        self.visual = Some(Visual::Bars(values.into_iter().collect()));
        self
    }

    /// 底部进度条，取值是 0 到 100 的百分比，适合占比。
    pub fn meter(mut self, percent: f64) -> Self {
        self.visual = Some(Visual::Meter(percent));
        self
    }

    /// 迷你图下方、分隔线之后的一行说明，同一排的指标卡因此底部对齐。
    pub fn footer(mut self, footer: impl IntoClosure<String>) -> Self {
        self.footer = Some(footer.into_closure());
        self
    }

    pub fn render(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render_as(ctx, self.loading.get(ctx), sink);
    }

    pub fn render_to_string(&self, ctx: &ClosureCtx<'_>) -> String {
        crate::sdui::render_to_string(|sink| self.render(ctx, sink))
    }

    /// 所在卡片整体加载中时按加载态渲染，保留标签与描述，数值换成骨架。
    pub(super) fn render_loading(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render_as(ctx, true, sink);
    }

    fn render_as(&self, ctx: &ClosureCtx<'_>, loading: bool, sink: &mut RenderSink<'_>) {
        let trend = self.trend.as_ref().map(|trend| trend.get(ctx));
        // 显示出来的对比文字自带趋势色，数字保持正文色。
        let compare = self.trend_label.is_some() && trend.is_some();
        let color = match (&self.color, trend) {
            (Some(color), _) => Some(color.get(ctx)),
            (None, Some(_)) if compare => None,
            (None, Some(trend)) => Some(trend.color(self.trend_inverse)),
            (None, None) => None,
        };
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::STAT.default_classes());
        sink.buf.push_static("\"");
        if let Some(color) = color {
            // 颜色写在卡片上，数字与 sparkline 走 currentcolor 继承，标签与描述在 CSS 里已固定为 muted。
            sink.buf.push_static(" style=\"color:");
            sink.buf.push_attr_escaped(color.text_var());
            sink.buf.push_static("\"");
        }
        if loading {
            sink.buf.push_static(" aria-busy=\"true\"");
        }
        sink.buf.push_static(">");

        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::STAT_LABEL.default_classes());
        sink.buf.push_static("\">");
        self.write_label(ctx, sink);
        sink.buf.push_static("</span>");

        if loading {
            self.write_skeleton(ctx, sink);
        } else {
            self.write_value_row(ctx, trend.filter(|_| !compare), sink);
        }

        if let (Some(trend), Some(label), false) =
            (trend.filter(|_| compare), &self.trend_label, loading)
        {
            self.write_compare(trend, &label.get(ctx), sink);
        }
        if !loading {
            self.write_foot(ctx, sink);
        }
        if let Some(description) = &self.description {
            sink.buf.push_static("<span class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::STAT_DESCRIPTION.default_classes());
            sink.buf.push_static("\">");
            sink.buf.push_escaped(&description.get(ctx));
            sink.buf.push_static("</span>");
        }
        if let Some(icon) = &self.icon {
            sink.buf.push_static("<span class=\"");
            sink.buf
                .push_attr_escaped(ElementKind::STAT_ICON.default_classes());
            sink.buf.push_static("\" aria-hidden=\"true\">");
            sink.buf.push_raw(icon.get(ctx).as_str());
            sink.buf.push_static("</span>");
        }
        sink.buf.push_static("</div>");
        push_style(sink, super::chrome_style());
    }

    /// 只有数值本身时保持单个 `.kxed-stat-value`，前后缀与趋势出现时才包一层横排容器。
    fn write_value_row(
        &self,
        ctx: &ClosureCtx<'_>,
        trend: Option<StatTrend>,
        sink: &mut RenderSink<'_>,
    ) {
        let class = ElementKind::STAT_VALUE.default_classes();
        let has_wrapper = self.prefix.is_some() || self.suffix.is_some() || trend.is_some();
        if has_wrapper {
            sink.buf.push_static("<div class=\"kxed-stat-value-row\">");
            if let Some(trend) = trend {
                let label = match &self.trend_label {
                    Some(label) => label.get(ctx),
                    None => trend.default_label(ctx),
                };
                sink.buf.push_static("<span class=\"kxed-stat-trend ");
                sink.buf.push_attr_escaped(trend.class());
                sink.buf.push_static("\"><span class=\"kxed-sr-only\">");
                sink.buf.push_escaped(&label);
                sink.buf.push_static("</span></span>");
            }
            if let Some(prefix) = &self.prefix {
                sink.buf.push_static("<span class=\"kxed-stat-prefix\">");
                sink.buf.push_escaped(&prefix.get(ctx));
                sink.buf.push_static("</span>");
            }
        }
        match &self.value {
            StatValue::Text(text) => {
                sink.buf.push_static("<span class=\"");
                sink.buf.push_attr_escaped(class);
                sink.buf.push_static("\">");
                sink.buf.push_escaped(&text.get(ctx));
                sink.buf.push_static("</span>");
            }
            StatValue::Number(number) => {
                sink.buf.push_static("<span class=\"");
                sink.buf.push_attr_escaped(class);
                sink.buf.push_static("\">");
                sink.buf.push_escaped(&self.format.format(*number, ctx));
                sink.buf.push_static("</span>");
            }
            StatValue::Countdown(countdown) => {
                countdown.render(class, sink);
                push_style(sink, display_style());
            }
        }
        if has_wrapper {
            if let Some(suffix) = &self.suffix {
                sink.buf.push_static("<span class=\"kxed-stat-suffix\">");
                sink.buf.push_escaped(&suffix.get(ctx));
                sink.buf.push_static("</span>");
            }
            sink.buf.push_static("</div>");
            push_style(sink, display_style());
        }
    }
}

impl crate::sdui::SchemaComponent for Stat {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render(ctx, sink);
    }
}
