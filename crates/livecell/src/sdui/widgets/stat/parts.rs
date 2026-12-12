//! 指标卡的局部渲染：标签链接、对比行、加载骨架与底部迷你图加页脚。

use super::{sparkline, Stat, StatTrend};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::widgets::display_style;
use crate::sdui::{push_style, RenderSink};

impl Stat {
    /// 标签文字是下钻链接的可访问名，CSS 再把链接的点击区铺满卡片。
    pub(super) fn write_label(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let label = self.label.get(ctx);
        let url = self.url.as_ref().map(|url| url.get(ctx));
        let Some(url) = url.filter(|url| !url.is_empty() && crate::sdui::url::is_safe_href(url))
        else {
            sink.buf.push_escaped(&label);
            return;
        };
        sink.buf.push_static("<a class=\"kxed-stat-link\" href=\"");
        sink.buf.push_attr_escaped(&url);
        sink.buf.push_static("\" data-livecell-navigate=\"\">");
        sink.buf.push_escaped(&label);
        sink.buf.push_static("</a>");
    }

    /// 带 `trend_label` 的趋势是一行可见的对比文字：三角加文字取趋势色，`trend_inverse` 照样对调。
    pub(super) fn write_compare(
        &self,
        trend: StatTrend,
        label: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let color = trend.color(self.trend_inverse);
        sink.buf
            .push_static("<span class=\"kxed-stat-compare\" style=\"color:");
        sink.buf.push_attr_escaped(color.text_var());
        sink.buf.push_static("\"><span class=\"kxed-stat-trend ");
        sink.buf.push_attr_escaped(trend.class());
        sink.buf.push_static("\" aria-hidden=\"true\"></span>");
        sink.buf.push_escaped(label);
        sink.buf.push_static("</span>");
        push_style(sink, display_style());
    }

    pub(super) fn write_skeleton(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::STAT_VALUE.default_classes());
        sink.buf
            .push_static(" kxed-stat-skeleton\" aria-hidden=\"true\"></span>");
        sink.buf.push_static("<span class=\"kxed-sr-only\">");
        sink.buf.push_escaped(&self.loading_label.get(ctx));
        sink.buf.push_static("</span>");
        push_style(sink, display_style());
    }

    /// 迷你图与页脚收进同一个底栏：卡片按最高的一张等高，底栏贴着卡片底边，同一排的指标卡因此底部对齐；只有迷你图时不加分隔线，保持折线卡片外观。
    pub(super) fn write_foot(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let has_visual = self.visual.as_ref().is_some_and(sparkline::has_content);
        let footer = self.footer.as_ref().map(|footer| footer.get(ctx));
        if !has_visual && footer.is_none() {
            return;
        }
        sink.buf.push_static("<div class=\"kxed-stat-foot\">");
        if let Some(visual) = self.visual.as_ref().filter(|v| sparkline::has_content(v)) {
            sparkline::render(visual, sink.buf);
        }
        if let Some(footer) = footer {
            sink.buf.push_static("<span class=\"kxed-stat-footer\">");
            sink.buf.push_escaped(&footer);
            sink.buf.push_static("</span>");
        }
        sink.buf.push_static("</div>");
        push_style(sink, display_style());
    }
}
