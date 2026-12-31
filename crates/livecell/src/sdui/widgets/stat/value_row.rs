//! 指标卡数值行：先解出要显示的内容（缺数据、文本、多段金额或倒计时），纯数值保持单节点，带前后缀时包横排容器。

use super::Stat;
use super::parts::TrendMark;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind};
use crate::sdui::widgets::countdown::Countdown;
use crate::sdui::widgets::display_style;
use crate::sdui::widgets::stat_value::StatValue;
use crate::sdui::{RenderSink, push_style};

/// 超过这个宽度单位数的取值按卡宽缩字号且不折行。
const FIT_FROM: usize = 8;
/// 超过这个单位数的文本不是读数（网址、整句说明），保持原字号折行。
const FIT_UNTIL: usize = 24;
/// 超过这个单位数的取值在手机两列布局里占整行。
const WIDE_FROM: usize = 10;
/// 多段金额排成一行时，两段之间的分隔折合的宽度单位数。
const AMOUNT_GAP: usize = 2;

pub(super) enum Shown<'a> {
    /// 没有数据：空文本、空金额列表或非有限数字。
    Missing,
    Text(String),
    Amounts(Vec<String>),
    Countdown(&'a Countdown),
}

pub(super) struct ValueRow<'a> {
    shown: Shown<'a>,
    prefix: Option<String>,
    suffix: Option<String>,
}

/// 估算的显示宽度，一个单位约为一个数字宽；中日韩等全角字符算两个。
fn units(text: &str) -> usize {
    text.chars()
        .map(|c| if c >= '\u{2E80}' { 2 } else { 1 })
        .sum()
}

impl ValueRow<'_> {
    pub(super) fn is_missing(&self) -> bool {
        matches!(self.shown, Shown::Missing)
    }

    fn text_units(&self, text: &str) -> usize {
        let affix = |affix: &Option<String>| affix.as_deref().map_or(0, units);
        units(text) + affix(&self.prefix) + affix(&self.suffix)
    }

    pub(super) fn is_wide(&self) -> bool {
        match &self.shown {
            Shown::Amounts(amounts) => amounts.len() > 1,
            Shown::Text(text) => (WIDE_FROM + 1..=FIT_UNTIL).contains(&self.text_units(text)),
            Shown::Missing | Shown::Countdown(_) => false,
        }
    }

    fn write_value(&self, sink: &mut RenderSink<'_>) {
        let class = ElementKind::STAT_VALUE.default_classes();
        match &self.shown {
            Shown::Missing => {
                let class = format!("{class} kxed-stat-empty");
                sink.render(crate::view! {
                    <span class={&class}>{"-"}</span>
                });
            }
            Shown::Text(text) => {
                let total = self.text_units(text);
                if (FIT_FROM + 1..=FIT_UNTIL).contains(&total) {
                    sink.render(crate::view! {
                        <span class={class} style=format!("--kxed-stat-chars:{total}")>{text}</span>
                    });
                } else {
                    sink.render(crate::view! {
                        <span class={class}>{text}</span>
                    });
                }
            }
            Shown::Amounts(amounts) => {
                let chars = amounts.iter().map(|text| units(text)).max().unwrap_or(1);
                let line = amounts.iter().map(|text| units(text)).sum::<usize>()
                    + AMOUNT_GAP * (amounts.len() - 1);
                let class = format!("{class} kxed-stat-amounts");
                sink.render(crate::view! {
                    <span class={&class} style=format!("--kxed-stat-chars:{chars};--kxed-stat-line-chars:{line}") role="list">
                        @for (idx, text) in amounts.iter().enumerate() key=idx {
                            @if idx > 0 {
                                {" "}
                            }
                            <span role="listitem">{text}</span>
                        }
                    </span>
                });
            }
            Shown::Countdown(countdown) => {
                countdown.render(class, sink);
                push_style(sink, display_style());
            }
        }
    }

    /// `mark` 是不带文字的涨跌箭头，紧挨着数值。
    pub(super) fn write(&self, mark: Option<&TrendMark>, sink: &mut RenderSink<'_>) {
        if self.prefix.is_none() && self.suffix.is_none() && mark.is_none() {
            self.write_value(sink);
            return;
        }
        let prefix_ref = self.prefix.as_deref();
        let suffix_ref = self.suffix.as_deref();
        let value_view = crate::Lazy::new(|s: &mut RenderSink<'_>| self.write_value(s));
        sink.render(crate::view! {
            <div class="kxed-stat-value-row">
                @if let Some(mark) = mark {
                    <span class={&mark.class}>
                        {&mark.icon}
                        <span class="kxed-sr-only">{&mark.direction}</span>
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

impl Stat {
    /// 缺数据时前后缀一起不显示，单独一个单位符号读不出含义。
    pub(super) fn value_row(&self, ctx: &ClosureCtx<'_>) -> ValueRow<'_> {
        let shown = match &self.value {
            StatValue::Text(text) => Some(text.get(ctx))
                .filter(|text| !text.is_empty())
                .map_or(Shown::Missing, Shown::Text),
            StatValue::Amounts(amounts) => Some(amounts.get(ctx))
                .filter(|amounts| !amounts.is_empty())
                .map_or(Shown::Missing, Shown::Amounts),
            StatValue::Number(number) if number.is_finite() => {
                Shown::Text(self.format.format(*number, ctx))
            }
            StatValue::Number(_) => Shown::Missing,
            StatValue::Countdown(countdown) => Shown::Countdown(countdown),
        };
        let missing = matches!(shown, Shown::Missing);
        let affix = |affix: &Option<Closure<String>>| {
            affix
                .as_ref()
                .filter(|_| !missing)
                .map(|affix| affix.get(ctx))
        };
        let (prefix, suffix) = (affix(&self.prefix), affix(&self.suffix));
        ValueRow {
            shown,
            prefix,
            suffix,
        }
    }
}
