//! 统计卡片组：一组指标卡铺成自适应栅格。每块 `Stat` 自己是一张卡片，外壳只承担标题、说明与页脚，默认样式因此不会出现卡片套卡片。

use super::chrome::WidgetChrome;
use super::stat::Stat;
use super::Widget;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Html, HtmlDiv, ToHtml};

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

    pub fn render(&self) -> Html {
        super::render_widget(self, &ClosureCtx::empty())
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

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        HtmlDiv::new()
            .class(ElementKind::STAT_GRID.default_classes())
            .children(self.stats.iter().map(|stat| stat.render(ctx)))
            .to_html()
    }

    fn skeleton(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        if self.stats.is_empty() {
            return None;
        }
        let grid = HtmlDiv::new()
            .class(ElementKind::STAT_GRID.default_classes())
            .role("status")
            .children(self.stats.iter().map(|stat| stat.render_loading(ctx)));
        Some(grid.to_html())
    }
}

crate::sdui::widget_chrome_builders!(StatWidget);
