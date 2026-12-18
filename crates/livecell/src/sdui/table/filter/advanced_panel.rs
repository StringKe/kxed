//! 独立摆放的业务高级搜索组件：可渲染在页面顶部、统计指标卡上方、侧栏或任意自定义布局中，
//! 与同表名的 `Table`、`BarFilter`、`QueryFilter` 或 `LightFilter` 共享同一份筛选状态与 URL（含 `<表>_fref` 句柄）。

use super::layout::{render_advanced_search, render_chips, FilterArea, FilterTexts};
use super::{AdvancedSearch, FilterState};
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::table::query::TableCapabilities;
use crate::sdui::table::state::TableState;
use crate::sdui::{RenderSink, RenderSsr};

pub struct AdvancedSearchPanel {
    state: TableState,
    search: AdvancedSearch,
    texts: FilterTexts,
    active_chips: bool,
}

impl AdvancedSearchPanel {
    /// 绑定独立 `FilterState`（适合同时驱动多个统计卡与列表的场景）。
    pub fn make(state: &FilterState, search: AdvancedSearch) -> Self {
        Self::for_table(state.state(), search)
    }

    /// 直接绑定 `TableState`（适合与同一张表的快捷工具条分散摆放在页面不同位置）。
    pub fn for_table(state: &TableState, search: AdvancedSearch) -> Self {
        Self {
            state: state.clone(),
            search,
            texts: FilterTexts::default(),
            active_chips: false,
        }
    }

    pub fn texts(mut self, texts: FilterTexts) -> Self {
        self.texts = texts;
        self
    }

    pub fn with_active_chips(mut self, active: bool) -> Self {
        self.active_chips = active;
        self
    }

    /// 导出本面板的全部筛选键白名单、非 URL 句柄与复合组，可与表格或其他独立筛选组件的 `capabilities()` 经 `TableCapabilities::merge` 合并。
    pub fn capabilities(&self) -> TableCapabilities {
        self.search.capabilities()
    }

    pub fn render_to_string(&self) -> String {
        crate::RenderSsrExt::render_to_string(self)
    }
}

impl RenderSsr for AdvancedSearchPanel {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for AdvancedSearchPanel {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.search.is_empty() {
            return;
        }
        let area = FilterArea {
            state: &self.state,
            ctx: *ctx,
            filters: &[],
            advanced_search: Some(&self.search),
            texts: &self.texts,
            visible: usize::MAX,
            columns: None,
            active_chips: self.active_chips,
            search: None,
            trigger: false,
            refresh: None,
        };
        render_advanced_search(&area, &self.search, sink);
        if self.active_chips {
            render_chips(&area, true, sink);
        }
    }
}
