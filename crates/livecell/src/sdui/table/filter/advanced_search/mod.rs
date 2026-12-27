//! 业务高级搜索表单：由应用按业务结构声明分组、分页签与固定筛选项，支持弹窗、抽屉、内联卡与独立 `AdvancedSearchPanel` 摆放。
//! 叶子直接复用 `TableFilter`，能力白名单、非 URL 句柄标记、`options_async` 缓存、Active Chips 与角标计数自动推导，无需重复声明键。

mod render;

use super::TableFilter;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::table::query::TableCapabilities;

/// 表单中的一个业务筛选项及其跨列宽度。
pub(super) struct SearchEntry {
    pub(super) filter: Box<dyn TableFilter>,
    pub(super) full_width: bool,
}

/// 表单中的一个业务页签（纯客户端零往返切换，全部面板渲染进 DOM 以保留未提交草稿）。
pub struct SearchTab {
    pub(super) label: Closure<String>,
    pub(super) columns: u8,
    pub(super) entries: Vec<SearchEntry>,
}

impl SearchTab {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            columns: 2,
            entries: Vec::new(),
        }
    }

    pub fn columns(mut self, columns: u8) -> Self {
        self.columns = columns.max(1);
        self
    }

    pub fn filter(mut self, filter: impl TableFilter) -> Self {
        self.entries.push(SearchEntry {
            filter: Box::new(filter),
            full_width: false,
        });
        self
    }

    /// 跨整行渲染（适合单选切换维度 + 批量多行文本框等宽控件）。
    pub fn full_width(mut self, filter: impl TableFilter) -> Self {
        self.entries.push(SearchEntry {
            filter: Box::new(filter),
            full_width: true,
        });
        self
    }
}

/// 业务高级搜索表单内的页签组。
pub struct SearchTabs {
    pub(super) name: String,
    pub(super) tabs: Vec<SearchTab>,
}

impl SearchTabs {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            tabs: Vec::new(),
        }
    }

    pub fn tab(
        mut self,
        label: impl IntoClosure<String>,
        build: impl FnOnce(SearchTab) -> SearchTab,
    ) -> Self {
        self.tabs.push(build(SearchTab::make(label)));
        self
    }
}

/// 业务高级搜索表单中的一个分组（如「会员基本信息」「其他信息」）。
pub struct FilterSection {
    pub(super) title: Closure<String>,
    pub(super) description: Option<Closure<String>>,
    pub(super) columns: u8,
    pub(super) entries: Vec<SearchEntry>,
    pub(super) tabs: Vec<SearchTabs>,
}

impl FilterSection {
    pub fn make(title: impl IntoClosure<String>) -> Self {
        Self {
            title: title.into_closure(),
            description: None,
            columns: 2,
            entries: Vec::new(),
            tabs: Vec::new(),
        }
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    pub fn columns(mut self, columns: u8) -> Self {
        self.columns = columns.max(1);
        self
    }

    pub fn filter(mut self, filter: impl TableFilter) -> Self {
        self.entries.push(SearchEntry {
            filter: Box::new(filter),
            full_width: false,
        });
        self
    }

    pub fn full_width(mut self, filter: impl TableFilter) -> Self {
        self.entries.push(SearchEntry {
            filter: Box::new(filter),
            full_width: true,
        });
        self
    }

    pub fn tabs(
        mut self,
        name: impl Into<String>,
        build: impl FnOnce(SearchTabs) -> SearchTabs,
    ) -> Self {
        self.tabs.push(build(SearchTabs::new(name)));
        self
    }
}

pub(super) enum SearchBlock {
    Entries {
        columns: u8,
        entries: Vec<SearchEntry>,
    },
    Section(FilterSection),
    Tabs(SearchTabs),
}

/// 业务高级搜索表单的呈现载体：默认右侧抽屉，边看列表边调整条件；也支持居中宽弹窗或内联独立卡片。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdvancedSearchPresentation {
    Modal,
    #[default]
    Drawer,
    Inline,
}

/// 应用按业务声明的高级搜索表单，可挂载在列表工具条或经 `AdvancedSearchPanel` 独立摆放在页面任意位置。
#[derive(Default)]
pub struct AdvancedSearch {
    title: Option<Closure<String>>,
    columns: u8,
    presentation: AdvancedSearchPresentation,
    pub(super) blocks: Vec<SearchBlock>,
}

impl AdvancedSearch {
    pub fn new() -> Self {
        Self {
            title: None,
            columns: 2,
            presentation: AdvancedSearchPresentation::Drawer,
            blocks: Vec::new(),
        }
    }

    pub fn make() -> Self {
        Self::new()
    }

    pub fn presentation(mut self, presentation: AdvancedSearchPresentation) -> Self {
        self.presentation = presentation;
        self
    }

    /// 居中宽弹窗，适合字段多、按业务分组或分页签的高级搜索。
    pub fn modal(self) -> Self {
        self.presentation(AdvancedSearchPresentation::Modal)
    }

    /// 右侧抽屉（默认），适合边看列表结果边调整漏斗条件。
    pub fn drawer(self) -> Self {
        self.presentation(AdvancedSearchPresentation::Drawer)
    }

    /// 内联卡片直接展开，适合独立摆放在页面顶部或统计卡上方。
    pub fn inline(self) -> Self {
        self.presentation(AdvancedSearchPresentation::Inline)
    }

    pub const fn current_presentation(&self) -> AdvancedSearchPresentation {
        self.presentation
    }

    /// 弹窗与触发按钮标题；未设置时使用 `FilterTexts.advanced`（「高级搜索」）。
    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = Some(title.into_closure());
        self
    }

    /// 顶层未分组项的默认列数（默认 2 列）。
    pub fn columns(mut self, columns: u8) -> Self {
        self.columns = columns.max(1);
        self
    }

    pub fn filter(mut self, filter: impl TableFilter) -> Self {
        self.push_top_entry(SearchEntry {
            filter: Box::new(filter),
            full_width: false,
        });
        self
    }

    pub fn full_width(mut self, filter: impl TableFilter) -> Self {
        self.push_top_entry(SearchEntry {
            filter: Box::new(filter),
            full_width: true,
        });
        self
    }

    pub fn section(
        mut self,
        title: impl IntoClosure<String>,
        build: impl FnOnce(FilterSection) -> FilterSection,
    ) -> Self {
        self.blocks
            .push(SearchBlock::Section(build(FilterSection::make(title))));
        self
    }

    pub fn tabs(
        mut self,
        name: impl Into<String>,
        build: impl FnOnce(SearchTabs) -> SearchTabs,
    ) -> Self {
        self.blocks
            .push(SearchBlock::Tabs(build(SearchTabs::new(name))));
        self
    }

    fn push_top_entry(&mut self, entry: SearchEntry) {
        let cols = self.columns.max(1);
        if let Some(SearchBlock::Entries { entries, .. }) = self.blocks.last_mut() {
            entries.push(entry);
        } else {
            self.blocks.push(SearchBlock::Entries {
                columns: cols,
                entries: vec![entry],
            });
        }
    }

    pub fn is_empty(&self) -> bool {
        self.all_filters().is_empty()
    }

    pub(crate) fn resolved_title(
        &self,
        ctx: &ClosureCtx<'_>,
        fallback: &Closure<String>,
    ) -> String {
        match &self.title {
            Some(title) => title.get(ctx),
            None => fallback.get(ctx),
        }
    }

    /// 遍历表单中声明的全部 `TableFilter`（按声明顺序）。
    pub(crate) fn all_filters(&self) -> Vec<&dyn TableFilter> {
        let mut out = Vec::new();
        for block in &self.blocks {
            match block {
                SearchBlock::Entries { entries, .. } => {
                    out.extend(entries.iter().map(|e| &*e.filter));
                }
                SearchBlock::Section(section) => {
                    out.extend(section.entries.iter().map(|e| &*e.filter));
                    for tabs in &section.tabs {
                        for tab in &tabs.tabs {
                            out.extend(tab.entries.iter().map(|e| &*e.filter));
                        }
                    }
                }
                SearchBlock::Tabs(tabs) => {
                    for tab in &tabs.tabs {
                        out.extend(tab.entries.iter().map(|e| &*e.filter));
                    }
                }
            }
        }
        out
    }

    /// 导出高级搜索表单所需的筛选键白名单、非 URL 句柄键与复合维度组。
    pub fn capabilities(&self) -> TableCapabilities {
        let filters = self.all_filters();
        let mut cap =
            TableCapabilities::new().filters(filters.iter().flat_map(|filter| filter.keys()));
        for filter in filters {
            cap = cap.multi_filters(filter.multi_keys());
            let off_url = filter.off_url_keys();
            if !off_url.is_empty() {
                cap = cap.off_url_filters(off_url);
            }
            if let Some((group_id, option_keys)) = filter.composite_group() {
                cap = cap.composite_group(group_id, option_keys);
            }
        }
        cap
    }
}
