//! 指标卡：label/value 数字块，可选前后缀、精度、金额、趋势、提醒标签、描述、图标、语义色、迷你图（折线、面积、柱、进度条）、页脚、下钻地址、加载态与倒计时。数值由调用方算好后传进来，卡片自己不取数、不轮询。

mod parts;
mod value_row;

use super::countdown::Countdown;
use super::sparkline::{self, Visual};
use super::stat_value::{NumberFormat, StatNumber, StatTrend, StatValue};
use crate::sdui::display::CURRENCY_PRECISION;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure};
use crate::sdui::{PreEscaped, RenderSink, push_style};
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
    badge: Option<(Closure<String>, Color)>,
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

    /// 多段金额：每项是一段已格式化的文本（如 `INR 423.45`），段内不折行，段间换行；卡片放不下最长的一段时整组缩小字号。
    pub fn amounts(
        label: impl IntoClosure<String>,
        amounts: impl IntoClosure<Vec<String>>,
    ) -> Self {
        Self::with_value(label, StatValue::Amounts(amounts.into_closure()))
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
            badge: None,
            loading: Closure::value(false),
            loading_label: crate::sdui::i18n::msg("sdui-loading"),
            visual: None,
            footer: None,
            url: None,
        }
    }

    closure_builders! {
        /// 下钻地址：整块卡片可点，走站内导航。地址过 `is_safe_href` 白名单，被拒时卡片不可点。
        url(url: String) => Some;
        description(description: String) => Some;
        /// 装饰图标，接受内置 `Icon` 或自定义 `PreEscaped<String>`。图标是装饰，标签已经说明了数字含义。
        icon(icon: PreEscaped<String>) => Some;
        /// 语义色。只收 `Color`，任意字符串不进 inline style。显式颜色优先于趋势色。基础外观下数值与迷你图跟着它走；后台外壳里只给图标块与迷你图着色（缺省主色），数值保持正文色。
        color(color: Color) => Some;
        prefix(prefix: String) => Some;
        suffix(suffix: String) => Some;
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

    /// 趋势方向：上升成功色、下降危险色、持平灰色。带 `trend_label` 时在数值下方显示涨跌标签，不带时数值旁只画箭头。缺数据或加载中不显示。
    pub fn trend(mut self, trend: impl IntoClosure<StatTrend>) -> Self {
        self.trend = Some(trend.into_closure());
        self
    }

    /// 需要注意的提醒标签（如 `需处理`），排在说明前；`label` 返回空串时不显示，按条件提醒写闭包即可。
    pub fn badge(mut self, label: impl IntoClosure<String>, color: Color) -> Self {
        self.badge = Some((label.into_closure(), color));
        self
    }

    /// 反向指标：下降是好事，趋势色随之对调。
    pub fn trend_inverse(mut self) -> Self {
        self.trend_inverse = true;
        self
    }

    closure_builders! {
        /// 涨跌标签里的文字（例如 `12.1%`），对比口径写在 `description`。读屏总是先念 `Up`、`Down` 或 `No change`。
        trend_label(label: String) => Some;
        /// 加载中：数值换成占位骨架，数字块带 `aria-busy`。
        loading(loading: bool);
        loading_label(label: String);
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
        let row = (!loading).then(|| self.value_row(ctx));
        let missing = row.as_ref().is_some_and(value_row::ValueRow::is_missing);
        // 缺数据或加载中没有可比的读数，不显示涨跌标签。
        let trend = self
            .trend
            .as_ref()
            .filter(|_| !loading && !missing)
            .map(|trend| trend.get(ctx));
        let badge = self
            .badge
            .as_ref()
            .filter(|_| !loading)
            .map(|(label, color)| (label.get(ctx), *color))
            .filter(|(label, _)| !label.is_empty());
        let mut stat_class = ElementKind::STAT.default_classes().to_string();
        if row.as_ref().is_some_and(value_row::ValueRow::is_wide) {
            stat_class.push_str(" kxed-stat-wide");
        }
        let stat_class = stat_class.as_str();
        let label = self.label.get(ctx);
        let label = label.as_str();
        let label_class = ElementKind::STAT_LABEL.default_classes();
        let icon_class = ElementKind::STAT_ICON.default_classes();
        // 带文字的涨跌标签自带颜色；不带文字时箭头排在数值旁。
        let compare = trend.filter(|_| self.trend_label.is_some());
        let mark = trend
            .filter(|_| self.trend_label.is_none())
            .map(|trend| self.trend_mark(ctx, trend));
        // `color` 是基础外观给数值与迷你图的着色；后台外壳里数值保持正文色，只有显式语义色经变量给图标块与迷你图。
        let style = match (&self.color, trend) {
            (Some(color), _) => {
                let var = color.get(ctx).text_var();
                Some(format!("color:{var};--kxed-stat-accent:{var}"))
            }
            (None, Some(trend)) if compare.is_none() => Some(format!(
                "color:{}",
                trend.color(self.trend_inverse).text_var()
            )),
            (None, _) => None,
        };
        let aria_busy = loading.then_some("true");
        let description = self.description.as_ref().map(|d| d.get(ctx));
        let icon = self.icon.as_ref().map(|i| i.get(ctx));
        let icon_ref = icon.as_ref();

        let label_body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            self.write_label(ctx, label, s);
        });
        let main_body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            match &row {
                Some(row) => row.write(mark.as_ref(), s),
                None => self.write_skeleton(ctx, s),
            }
            self.write_meta(ctx, compare, badge.clone(), description.as_deref(), s);
            if !loading {
                self.write_foot(ctx, missing, s);
            }
        });

        sink.render(crate::view! {
            <div class={stat_class} style={style.as_deref()} aria-busy={aria_busy}>
                <span class={label_class} title={label}>{&label_body}</span>
                @if let Some(icon) = icon_ref {
                    <span class={icon_class} aria-hidden="true">{icon}</span>
                }
                {&main_body}
            </div>
        });
        push_style(sink, super::chrome_style());
    }
}

impl crate::sdui::SchemaComponent for Stat {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render(ctx, sink);
    }
}
