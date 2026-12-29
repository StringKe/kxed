//! 统计卡片组：一组指标卡铺成自适应栅格。每块 `Stat` 自己是一张卡片，外壳只承担标题、说明与页脚，默认样式因此不会出现卡片套卡片。

use super::Widget;
use super::chrome::WidgetChrome;
use super::stat::Stat;
use crate::sdui::RenderSink;
use crate::sdui::schema::{ClosureCtx, ElementKind};

pub struct StatWidget {
    chrome: WidgetChrome,
    stats: Vec<Stat>,
}

impl StatWidget {
    /// 缺省占满整行，组内的卡片在里面均分；只有一张卡、要与别的部件并排时写 `column_span(1u8)`。
    pub fn make() -> Self {
        Self {
            chrome: WidgetChrome::new().column_span_full(),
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
        if crate::sdui::schema::nested::collecting(ctx) {
            return;
        }
        let class = ElementKind::STAT_GRID.default_classes();
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            for stat in &self.stats {
                stat.render(ctx, s);
            }
        });
        sink.render(crate::view! {
            <div class={class}>{&body}</div>
        });
    }

    fn render_skeleton(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) -> bool {
        if self.stats.is_empty() {
            return false;
        }
        let class = ElementKind::STAT_GRID.default_classes();
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            for stat in &self.stats {
                stat.render_loading(ctx, s);
            }
        });
        sink.render(crate::view! {
            <div class={class} role="status">{&body}</div>
        });
        true
    }
}

crate::sdui::widget_chrome_builders!(StatWidget);
