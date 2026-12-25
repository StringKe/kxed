//! 指标卡的局部渲染：标签链接、对比行、加载骨架与底部迷你图加页脚。

use super::{Stat, StatTrend, sparkline};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::widgets::display_style;
use crate::sdui::{RenderSink, push_style};

impl Stat {
    /// 标签文字是下钻链接的可访问名，CSS 再把链接的点击区铺满卡片；箭头放在链接外，链接的伪元素留给整卡热区。
    pub(super) fn write_label(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let label = self.label.get(ctx);
        let url = self.url.as_ref().map(|url| url.get(ctx));
        let Some(url) = url.filter(|url| !url.is_empty() && crate::sdui::url::is_safe_href(url))
        else {
            sink.buf.push_escaped(&label);
            return;
        };
        sink.render(crate::view! {
            <a class="kxed-stat-link" href={&url} data-livecell-navigate="">{&label}</a>
            <span class="kxed-stat-link-icon" aria-hidden="true">{crate::sdui::icons::arrow_right()}</span>
        });
    }

    /// 带 `trend_label` 的趋势是一行可见的对比文字：三角加文字取趋势色，`trend_inverse` 照样对调。
    pub(super) fn write_compare(&self, trend: StatTrend, label: &str, sink: &mut RenderSink<'_>) {
        let color = trend.color(self.trend_inverse);
        let style = format!("color:{}", color.text_var());
        let trend_class = format!("kxed-stat-trend {}", trend.class());
        sink.render(crate::view! {
            <span class="kxed-stat-compare" style={&style}>
                <span class={&trend_class} aria-hidden="true"></span>
                {label}
            </span>
        });
        push_style(sink, display_style());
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

    /// 迷你图与页脚收进同一个底栏：卡片按最高的一张等高，底栏贴着卡片底边，同一排的指标卡因此底部对齐；只有迷你图时不加分隔线，保持折线卡片外观。
    pub(super) fn write_foot(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let visual = self.visual.as_ref().filter(|v| sparkline::has_content(v));
        let footer = self.footer.as_ref().map(|footer| footer.get(ctx));
        if visual.is_none() && footer.is_none() {
            return;
        }
        let footer_ref = footer.as_deref();
        let visual_view = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(visual) = visual {
                sparkline::render(visual, s);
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
