//! 统计卡片组：一组指标卡铺成自适应栅格。每块 `Stat` 自己是一张卡片，外壳只承担标题、说明与页脚，默认样式因此不会出现卡片套卡片。

use super::chrome::WidgetChrome;
use super::stat::Stat;
use super::Widget;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::RenderSink;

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

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::STAT_GRID.default_classes());
        sink.buf.push_static("\">");
        for stat in &self.stats {
            stat.render(ctx, sink);
        }
        sink.buf.push_static("</div>");
    }

    fn skeleton(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) -> bool {
        if self.stats.is_empty() {
            return false;
        }
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::STAT_GRID.default_classes());
        sink.buf.push_static("\" role=\"status\">");
        for stat in &self.stats {
            stat.render_loading(ctx, sink);
        }
        sink.buf.push_static("</div>");
        true
    }
}

crate::sdui::widget_chrome_builders!(StatWidget);
