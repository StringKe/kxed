//! 声明式顶部筛选栏 `FilterBar` 与层级包装器。

pub use super::field::{FilterBuilder, FilterField, FilterFieldKind};

use super::layout::{FilterTexts, FiltersLayout, DEFAULT_VISIBLE_FILTERS};
use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::table::query::TableCapabilities;
use crate::sdui::RenderSink;

/// 一站式筛选栏配置：组合基础/高级表单筛选器、布局与高级条件构建器。
pub struct FilterBar {
    pub(crate) layout: FiltersLayout,
    pub(crate) filters: Vec<Box<dyn TableFilter>>,
    pub(crate) visible_count: usize,
    pub(crate) columns: Option<u8>,
    pub(crate) active_chips: bool,
    pub(crate) builder: Option<FilterBuilder>,
    pub(crate) advanced_modal: bool,
    pub(crate) texts: Option<FilterTexts>,
}

impl Default for FilterBar {
    fn default() -> Self {
        Self::new()
    }
}

impl FilterBar {
    pub fn new() -> Self {
        Self {
            layout: FiltersLayout::Bar,
            filters: Vec::new(),
            visible_count: DEFAULT_VISIBLE_FILTERS,
            columns: None,
            active_chips: true,
            builder: None,
            advanced_modal: false,
            texts: None,
        }
    }

    pub fn bar(mut self) -> Self {
        self.layout = FiltersLayout::Bar;
        self
    }

    pub fn query(mut self) -> Self {
        self.layout = FiltersLayout::Query;
        self
    }

    pub fn light(mut self) -> Self {
        self.layout = FiltersLayout::Light;
        self
    }

    pub fn panel(mut self) -> Self {
        self.layout = FiltersLayout::Panel;
        self
    }

    pub fn layout(mut self, layout: FiltersLayout) -> Self {
        self.layout = layout;
        self
    }

    pub fn basic(mut self, filter: impl TableFilter) -> Self {
        self.filters.push(wrap_tier(filter, FilterTier::Basic));
        self
    }

    pub fn advanced(mut self, filter: impl TableFilter) -> Self {
        self.filters.push(wrap_tier(filter, FilterTier::Advanced));
        self
    }

    pub fn filter(mut self, filter: impl TableFilter) -> Self {
        self.filters.push(Box::new(filter));
        self
    }

    pub fn filters<F: TableFilter>(mut self, filters: impl IntoIterator<Item = F>) -> Self {
        self.filters.extend(
            filters
                .into_iter()
                .map(|filter| Box::new(filter) as Box<dyn TableFilter>),
        );
        self
    }

    pub fn with_visible_count(mut self, count: usize) -> Self {
        self.visible_count = count;
        self
    }

    pub fn with_columns(mut self, columns: u8) -> Self {
        self.columns = Some(columns);
        self
    }

    pub fn with_active_chips(mut self, active: bool) -> Self {
        self.active_chips = active;
        self
    }

    pub fn builder(mut self, builder: FilterBuilder) -> Self {
        self.builder = Some(builder);
        self
    }

    /// 挂接次级高级规则弹窗构造器（`FiltersLayout::Query` 下点击操作列「高级筛选」显式弹出）。
    pub fn advanced_modal(mut self, builder: FilterBuilder) -> Self {
        self.builder = Some(builder);
        self.advanced_modal = true;
        self
    }

    pub fn texts(mut self, texts: FilterTexts) -> Self {
        self.texts = Some(texts);
        self
    }

    pub fn capabilities(&self) -> TableCapabilities {
        let mut cap =
            TableCapabilities::new().filters(self.filters.iter().flat_map(|filter| filter.keys()));
        for filter in &self.filters {
            if let Some((group_id, option_keys)) = filter.composite_group() {
                cap = cap.composite_group(group_id, option_keys);
            }
        }
        match &self.builder {
            Some(builder) => cap.merge(builder.capabilities()),
            None => cap,
        }
    }
}

struct TierOverride {
    inner: Box<dyn TableFilter>,
    tier: FilterTier,
}

pub(crate) fn wrap_tier(filter: impl TableFilter, tier: FilterTier) -> Box<dyn TableFilter> {
    Box::new(TierOverride {
        inner: Box::new(filter),
        tier,
    })
}

impl TableFilter for TierOverride {
    fn keys(&self) -> Vec<String> {
        self.inner.keys()
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        self.inner.label(ctx)
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        self.inner.control(filter, sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        self.inner.indicator(filter)
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        self.inner.summary(filter)
    }

    fn is_outer_label_hidden(&self) -> bool {
        self.inner.is_outer_label_hidden()
    }

    fn composite_group(&self) -> Option<(String, Vec<Vec<String>>)> {
        self.inner.composite_group()
    }

    fn active_chips(&self, filter: &PreparedFilter<'_>) -> Vec<(String, String, String)> {
        self.inner.active_chips(filter)
    }

    #[cfg(feature = "fly")]
    fn async_options_loader(&self) -> Option<(String, super::select::AsyncFilterOptionsLoader)> {
        self.inner.async_options_loader()
    }

    #[cfg(feature = "fly")]
    fn async_options_loaders(&self) -> Vec<(String, super::select::AsyncFilterOptionsLoader)> {
        self.inner.async_options_loaders()
    }
}
