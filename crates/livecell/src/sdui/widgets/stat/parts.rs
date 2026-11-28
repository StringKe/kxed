//! 指标卡的局部渲染：标签链接、对比行、加载骨架与底部迷你图加页脚。

use super::{sparkline, Stat, StatTrend};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::widgets::display_style;
use crate::sdui::{Html, HtmlA, HtmlDiv, HtmlSpan, ToHtml};

impl Stat {
    /// 标签文字是下钻链接的可访问名，CSS 再把链接的点击区铺满卡片。
    pub(super) fn label(&self, ctx: &ClosureCtx<'_>) -> Html {
        let label = Html::text(&self.label.get(ctx));
        let url = self.url.as_ref().map(|url| url.get(ctx));
        let Some(url) = url.filter(|url| !url.is_empty() && crate::sdui::url::is_safe_href(url))
        else {
            return label;
        };
        HtmlA::new()
            .class("kxed-stat-link")
            .href(url)
            .data("livecell-navigate", "")
            .child(label)
            .to_html()
    }

    /// 带 `trend_label` 的趋势是一行可见的对比文字：三角加文字取趋势色，`trend_inverse` 照样对调。
    pub(super) fn compare(&self, trend: StatTrend, label: &str) -> Html {
        let color = trend.color(self.trend_inverse);
        HtmlSpan::new()
            .class("kxed-stat-compare")
            .attr("style", format!("color:{}", color.text_var()))
            .child(
                HtmlSpan::new()
                    .class("kxed-stat-trend")
                    .class(trend.class())
                    .aria("hidden", "true"),
            )
            .child(Html::text(label))
            .to_html()
            .style(display_style())
    }

    pub(super) fn skeleton(&self, ctx: &ClosureCtx<'_>) -> Html {
        Html::fragment([
            HtmlSpan::new()
                .class(ElementKind::STAT_VALUE.default_classes())
                .class("kxed-stat-skeleton")
                .aria("hidden", "true")
                .to_html(),
            HtmlSpan::new()
                .class("kxed-sr-only")
                .child(Html::text(&self.loading_label.get(ctx)))
                .to_html(),
        ])
        .style(display_style())
    }

    /// 迷你图与页脚收进同一个底栏：卡片按最高的一张等高，底栏贴着卡片底边，同一排的指标卡因此底部对齐；只有迷你图时不加分隔线，保持折线卡片外观。
    pub(super) fn foot(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let visual = self.visual.as_ref().and_then(sparkline::render);
        let footer = self.footer.as_ref().map(|footer| footer.get(ctx));
        if visual.is_none() && footer.is_none() {
            return None;
        }
        let mut foot = HtmlDiv::new().class("kxed-stat-foot").children(visual);
        if let Some(footer) = footer {
            foot = foot.child(
                HtmlSpan::new()
                    .class("kxed-stat-footer")
                    .child(Html::text(&footer)),
            );
        }
        Some(foot.to_html().style(display_style()))
    }
}
