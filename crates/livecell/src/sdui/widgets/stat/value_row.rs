//! 指标卡数值行渲染：纯数值保持单节点，前后缀或内联趋势出现时包横排容器。

use super::Stat;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::widgets::display_style;
use crate::sdui::widgets::stat_value::{StatTrend, StatValue};
use crate::sdui::{RenderSink, push_style};

impl Stat {
    /// 只有数值本身时保持单个 `.kxed-stat-value`，前后缀与趋势出现时才包一层横排容器。
    pub(super) fn write_value_row(
        &self,
        ctx: &ClosureCtx<'_>,
        trend: Option<StatTrend>,
        sink: &mut RenderSink<'_>,
    ) {
        let class = ElementKind::STAT_VALUE.default_classes();
        let has_wrapper = self.prefix.is_some() || self.suffix.is_some() || trend.is_some();
        let write_value = |s: &mut RenderSink<'_>| match &self.value {
            StatValue::Text(text) => {
                let text = text.get(ctx);
                s.render(crate::view! {
                    <span class={class}>{&text}</span>
                });
            }
            StatValue::Amounts(amounts) => {
                let amounts = amounts.get(ctx);
                let chars = amounts.iter().map(|text| text.chars().count()).max();
                let chars = chars.unwrap_or(1);
                let class = format!("{class} kxed-stat-amounts");
                s.render(crate::view! {
                    <span class={&class} style=format!("--kxed-stat-chars:{chars}") role="list">
                        @for (idx, text) in amounts.iter().enumerate() key=idx {
                            @if idx > 0 {
                                {" "}
                            }
                            <span role="listitem">{text}</span>
                        }
                    </span>
                });
            }
            StatValue::Number(number) => {
                let formatted = self.format.format(*number, ctx);
                s.render(crate::view! {
                    <span class={class}>{&formatted}</span>
                });
            }
            StatValue::Countdown(countdown) => {
                countdown.render(class, s);
                push_style(s, display_style());
            }
        };
        if !has_wrapper {
            write_value(sink);
            return;
        }
        let trend_info = trend.map(|trend| {
            let label = match &self.trend_label {
                Some(label) => label.get(ctx),
                None => trend.default_label(ctx),
            };
            (format!("kxed-stat-trend {}", trend.class()), label)
        });
        let trend_ref = trend_info.as_ref();
        let prefix = self.prefix.as_ref().map(|p| p.get(ctx));
        let prefix_ref = prefix.as_deref();
        let suffix = self.suffix.as_ref().map(|s| s.get(ctx));
        let suffix_ref = suffix.as_deref();
        let value_view = crate::Lazy::new(write_value);
        sink.render(crate::view! {
            <div class="kxed-stat-value-row">
                @if let Some((trend_class, trend_label)) = trend_ref {
                    <span class={trend_class}>
                        <span class="kxed-sr-only">{trend_label}</span>
                    </span>
                }
                @if let Some(prefix) = prefix_ref {
                    <span class="kxed-stat-prefix">{prefix}</span>
                }
                {&value_view}
                @if let Some(suffix) = suffix_ref {
                    <span class="kxed-stat-suffix">{suffix}</span>
                }
            </div>
        });
        push_style(sink, display_style());
    }
}
