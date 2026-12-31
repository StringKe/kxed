//! 指标卡的局部渲染：标签链接、说明行的涨跌与提醒标签、加载骨架与底部迷你图加页脚。

use super::{Stat, StatTrend, sparkline};
use crate::sdui::schema::{ClosureCtx, Color, ElementKind};
use crate::sdui::widgets::display_style;
use crate::sdui::{RenderSink, icons, push_style};
use kxed_view::PreEscaped;

/// 数值旁的涨跌箭头。
pub(super) struct TrendMark {
    pub(super) class: String,
    pub(super) icon: PreEscaped<String>,
    pub(super) direction: String,
}

/// 基础外观用 CSS 三角并藏起这枚图标，后台外壳显示图标。
fn arrow(trend: StatTrend) -> PreEscaped<String> {
    match trend {
        StatTrend::Up => icons::arrow_up(),
        StatTrend::Down => icons::arrow_down(),
        StatTrend::Flat => icons::minus(),
    }
}

impl Stat {
    /// 标签文字是下钻链接的可访问名，CSS 再把链接的点击区铺满卡片；箭头放在链接外，链接的伪元素留给整卡热区。
    pub(super) fn write_label(&self, ctx: &ClosureCtx<'_>, label: &str, sink: &mut RenderSink<'_>) {
        let url = self.url.as_ref().map(|url| url.get(ctx));
        let Some(url) = url.filter(|url| !url.is_empty() && crate::sdui::url::is_safe_href(url))
        else {
            sink.buf.push_escaped(label);
            return;
        };
        sink.render(crate::view! {
            <a class="kxed-stat-link" href={&url} data-livecell-navigate="">{label}</a>
            <span class="kxed-stat-link-icon" aria-hidden="true">{icons::arrow_right()}</span>
        });
    }

    /// 带 `trend_label` 的涨跌标签、提醒标签与说明排在同一行。箭头是装饰，方向另给读屏文字。
    pub(super) fn write_meta(
        &self,
        ctx: &ClosureCtx<'_>,
        trend: Option<StatTrend>,
        badge: Option<(String, Color)>,
        description: Option<&str>,
        sink: &mut RenderSink<'_>,
    ) {
        if trend.is_none() && badge.is_none() && description.is_none() {
            return;
        }
        let chip = trend.zip(self.trend_label.as_ref()).map(|(trend, label)| {
            let color = trend.color(self.trend_inverse).class();
            (
                format!("kxed-stat-compare {color}"),
                format!("kxed-stat-trend {}", trend.class()),
                arrow(trend),
                trend.default_label(ctx),
                label.get(ctx),
            )
        });
        let chip_ref = chip.as_ref();
        let badge = badge.map(|(label, color)| {
            let class = format!("kxed-stat-badge {}", color.class());
            (class, label)
        });
        let badge_ref = badge.as_ref();
        let desc_class = ElementKind::STAT_DESCRIPTION.default_classes();
        let tagged = chip_ref.is_some() || badge_ref.is_some();
        sink.render(crate::view! {
            <div class="kxed-stat-meta">
                @if let Some((chip_class, trend_class, icon, direction, label)) = chip_ref {
                    <span class={chip_class}>
                        <span class={trend_class} aria-hidden="true">{icon}</span>
                        <span class="kxed-sr-only">{direction}</span>
                        {label}
                    </span>
                }
                @if let Some((badge_class, badge_label)) = badge_ref {
                    <span class={badge_class}>{badge_label}</span>
                }
                @if let Some(description) = description {
                    <span class={desc_class}>{description}</span>
                }
            </div>
        });
        // 只有说明文字的卡不需要扩展样式表。
        if tagged {
            push_style(sink, display_style());
        }
    }

    pub(super) fn trend_mark(&self, ctx: &ClosureCtx<'_>, trend: StatTrend) -> TrendMark {
        let color = trend.color(self.trend_inverse).class();
        TrendMark {
            class: format!("kxed-stat-trend {} {color}", trend.class()),
            icon: arrow(trend),
            direction: trend.default_label(ctx),
        }
    }

    pub(super) fn write_skeleton(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let class = format!(
            "{} kxed-stat-skeleton",
            ElementKind::STAT_VALUE.default_classes()
        );
        let loading_label = self.loading_label.get(ctx);
        sink.render(crate::view! {
            <span class={&class} aria-hidden="true"></span>
            <span class="kxed-sr-only">{&loading_label}</span>
        });
        push_style(sink, display_style());
    }

    /// 迷你图与页脚收进同一个底栏：卡片按最高的一张等高，底栏贴着卡片底边，同一排的指标卡因此底部对齐。声明了趋势图但没有数据时画一条虚线，位置保留。
    pub(super) fn write_foot(
        &self,
        ctx: &ClosureCtx<'_>,
        missing: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let visual = self.visual.as_ref();
        let footer = self.footer.as_ref().map(|footer| footer.get(ctx));
        if visual.is_none() && footer.is_none() {
            return;
        }
        let footer_ref = footer.as_deref();
        let visual_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            let Some(visual) = visual else {
                return;
            };
            let meter = matches!(visual, sparkline::Visual::Meter(_));
            if meter || (!missing && sparkline::has_content(visual)) {
                sparkline::render(visual, s);
            } else {
                s.render(crate::view! {
                    <div class="kxed-stat-chart kxed-stat-chart-empty" aria-hidden="true"></div>
                });
            }
        });
        sink.render(crate::view! {
            <div class="kxed-stat-foot">
                {&visual_view}
                @if let Some(footer) = footer_ref {
                    <span class="kxed-stat-footer">{footer}</span>
                }
            </div>
        });
        push_style(sink, display_style());
    }
}
